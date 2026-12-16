//! wgpu rendering onto the layer-shell surface.
//!
//! Draws the scene assembled by [`crate::content`]: instanced rounded
//! rectangles (card background, hover highlights) via an SDF shader,
//! app icons as instanced quads over one `ICON_SIZE`² texture array,
//! and app names via glyphon. Grid content is clipped with a scissor
//! rect; everything below the surface edge is clipped by the
//! framebuffer. Text and icons fade with the card's animation alpha.

use std::time::{Duration, Instant};
use std::ptr::NonNull;

use anyhow::{anyhow, Context};
use glyphon::{
    Attrs, Buffer as TextBuffer, Cache as TextCache, Family, FontSystem, Metrics, Resolution,
    Shaping, SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer, Viewport, Weight,
};
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Proxy};
use wgpu::util::DeviceExt;

use crate::apps::{ICON_MIPS, ICON_SIZE};
use crate::content::Scene;

/// The largest texture side the device is asked for — and so the largest
/// framebuffer a surface may have (`App::surface_scale` caps the scale to it).
pub const MAX_TEXTURE_SIDE: u32 = 8192;

/// Global uniforms shared by the rect and icon pipelines.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    screen: [f32; 2],
    alpha: f32,
    time: f32,
    cursor: [f32; 2], // pointer in surface pixels; [-9999,-9999] = absent
    squircle: f32,    // icon corner superellipse exponent (icon.wgsl only; 0 = off)
    thumb_base: f32,  // first thumbnail texture layer (icon.wgsl; ≥ it skips squircle)
    // Banner blister: (bar_edge_y, k, _, _); the sunset module's banner rect
    // smooth-unions with the half-plane above bar_edge_y. x < -9000 = off.
    neck: [f32; 4],
    // THE NIGHT LIGHT (Max, 2026-10-15: "en dark mode, la iluminacion en
    // general deberia ser mucho mas dramatica"): x = 1 in the dark look, 0 in
    // the light. The glass and the icon plates light themselves from above
    // with it (rounded_rect.wgsl, icon.wgsl); the rest is free.
    light: [f32; 4],
    // THE ICON FILTER (icon.wgsl): see `palette::icon_filter`.
    filt: [[f32; 4]; 7],
    // THE WALLPAPERS' GRADE (icon.wgsl): see `wall_tint::Grade::uniform`.
    wall: [[f32; 4]; 7],
}

/// Physical px of room a label's layout width gets beyond its box (see the
/// shaping in `draw`): absorbs the f32 rounding between a width measured in
/// logical px and the same text shaped in physical px.
const WIDTH_SLACK: f32 = 0.5;

/// Per-instance data for one rounded rectangle.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct RectInstance {
    rect_min: [f32; 2],
    rect_max: [f32; 2],
    color: [f32; 4],
    radius: f32,
    glass: f32,  // 0 = solid fill, 1 = liquid-glass material
    border: f32, // 0 = filled; >0 = stroke width just inside the edge
    _pad: f32,
}

/// Per-instance data for one top-edge shadow band.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ShadowInstance {
    rect_min: [f32; 2],
    rect_max: [f32; 2],
    color: [f32; 4],
    radius: f32,
    blur: f32,
    edges: [f32; 4],
}

/// Per-instance data for one icon quad.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct IconInstance {
    rect_min: [f32; 2],
    rect_max: [f32; 2],
    layer: u32,
    // Silhouette tint: rgb colour + strength in a (0 = untinted). Packed
    // contiguously (offset 20) so `vertex_attr_array` lays it out with no
    // padding.
    tint: [f32; 4],
    // Progress-ring mode: >=0 draws a circular install ring that filled, <0
    // draws the icon. Offset 36.
    ring: f32,
    // Squircle plate drawn under the glyph in-shader (rgba; a <= 0 = none).
    // Offset 40.
    plate: [f32; 4],
    // The quad turned by this many radians about its middle (the dock's bin:
    // its lid and its can). Offset 56.
    rot: f32,
    // The icon's own opacity (1 = whole): the dock's icons wear "Dock icons"
    // (`Scene::icon_fade`). Offset 60 → 64 bytes, Pod-clean.
    fade: f32,
}

/// Per-instance data for the open box's frosted backdrop quad.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BoxBackdropInstance {
    rect_min: [f32; 2],
    rect_max: [f32; 2],
    radius: f32,
    screen: [f32; 2],
    _pad: f32,
}

/// A SURFACE THE GPU CAN NO LONGER DRAW ON (2026-12-10, the dev box's TCL
/// waking from its sleep): the compositor took the surface's buffers back
/// without a word, every acquire timed out, and reconfiguring it failed
/// ("Surface does not support the adapter's queue family"). The bar tried
/// again every frame, a 2 s stall each (two acquires' timeouts), until the
/// dock was restarted by hand. Now the renderer says so ONCE and draws
/// nothing more until it is moved onto a new surface ([`Renderer::retarget`]):
/// its owner makes its layer again where it is (`App::part_surface_lost`,
/// `App::dock_surface_lost`) — what a move to another screen does.
#[derive(Debug)]
pub(crate) struct SurfaceLost;

impl std::fmt::Display for SurfaceLost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the surface is lost; it has to be made again")
    }
}

impl std::error::Error for SurfaceLost {}

/// Whether a render failed because its surface is lost ([`SurfaceLost`]).
pub(crate) fn is_surface_lost(e: &anyhow::Error) -> bool {
    e.downcast_ref::<SurfaceLost>().is_some()
}

/// How a part whose surface keeps being lost is made again: at once the
/// first time, then after a pause that grows while it keeps being lost —
/// the cause still there (the runtime dir full, 2026-12-10), each remake is
/// a new renderer and the first frame on it two acquire timeouts, so a
/// remake every frame would stall the shell as the lost surface did. A
/// quiet [`REMAKE_FORGET`] since the last one and it starts over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Remade {
    pub(crate) at: Instant,
    pub(crate) n: u32,
}

const REMAKE_FIRST: Duration = Duration::from_secs(5);
const REMAKE_MOST: Duration = Duration::from_secs(60);
const REMAKE_FORGET: Duration = Duration::from_secs(120);

/// Whether a part lost (again) at `now` is made again now — the new count
/// if so — given its last remake.
pub(crate) fn remake_now(last: Option<Remade>, now: Instant) -> Option<Remade> {
    let Some(r) = last else {
        return Some(Remade { at: now, n: 1 });
    };
    let since = now.saturating_duration_since(r.at);
    if since >= REMAKE_FORGET {
        return Some(Remade { at: now, n: 1 });
    }
    let wait = REMAKE_FIRST.saturating_mul(1 << (r.n.saturating_sub(1)).min(5)).min(REMAKE_MOST);
    (since >= wait).then_some(Remade { at: now, n: r.n + 1 })
}

/// A wgpu error nobody asked to catch: logged, never fatal (see
/// `on_uncaptured_error`). The first few in full, then one in a thousand, so
/// an error repeated every frame cannot fill the log.
fn gpu_error(e: wgpu::Error) {
    static SEEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = SEEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if n < 20 || n.is_multiple_of(1000) {
        tracing::error!("wgpu error #{} (not fatal): {e}", n + 1);
    }
}

/// The GPU the whole shell draws on: one wgpu instance, adapter, device and
/// queue, opened by the first [`Renderer`] and cloned (they are handles) by
/// every later one.
///
/// Each renderer used to open its OWN device. On the Acer (Intel HD 5500,
/// hasvk) the kernel's per-client accounting showed what that cost: 311 +
/// 223 + 144 MB of resident GPU memory for dock, OPTIONS bar and deck — the
/// deck's 144 MB for a strip that was not even on screen is all device
/// overhead — on a machine with 3.8 GB (night audit, 2026-10-04). It also
/// meant three walks of the adapter ladder at every start.
#[derive(Clone)]
struct SharedGpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

/// How many measured widths are kept before the table starts over.
const MEASURED_CAP: usize = 2048;

thread_local! {
    /// Text widths already measured (see [`Renderer::measure_text`]), and the
    /// scratch string their keys are built in.
    static MEASURED: std::cell::RefCell<(std::collections::HashMap<String, f32>, String)> =
        std::cell::RefCell::new((std::collections::HashMap::new(), String::new()));
}

/// A label shaped for a frame and kept for the next ones: the OPTIONS bar's
/// labels are all "volatile" (uncached — their text can change at any time),
/// so every one of them was shaped again on every frame, ten per frame
/// through a whole box animation in which none of them changed.
struct VolatileLabel {
    buffer: TextBuffer,
    /// The width it was shaped within (physical px)…
    max_w: f32,
    /// …and whether the whole text fit on one line of `line_w` px: then the
    /// same buffer is right for any bound at least that wide.
    fits: bool,
    line_w: f32,
    /// The last frame that drew it.
    used: u64,
}

/// Frames an unused volatile label is kept for (a blink, a list scrolled back).
const VOLATILE_KEEP: u64 = 90;

type SharedFonts = std::rc::Rc<std::cell::RefCell<FontSystem>>;
type SharedSwash = std::rc::Rc<std::cell::RefCell<SwashCache>>;

thread_local! {
    static SHARED_TEXT: std::cell::RefCell<Option<(SharedFonts, SharedSwash)>> =
        const { std::cell::RefCell::new(None) };
    /// When a surface of the shell last presented a frame.
    static LAST_PRESENT: std::cell::Cell<Option<std::time::Instant>> =
        const { std::cell::Cell::new(None) };
}

/// When the shell itself last changed the screen (any surface's last present).
pub(crate) fn last_present() -> Option<std::time::Instant> {
    LAST_PRESENT.with(std::cell::Cell::get)
}

/// The one font system (and glyph-image cache) every renderer shapes and
/// rasterises with. Each renderer used to build its own: the monospace faces
/// parsed three times at start, and the same strings shaped and rasterised
/// into three separate caches (the panel's pills are drawn by the dock AND
/// by the OPTIONS bar).
fn shared_text() -> (SharedFonts, SharedSwash) {
    SHARED_TEXT.with(|t| {
        t.borrow_mut()
            .get_or_insert_with(|| {
                // (Made ahead on a thread, when it was: `warm_fonts`.)
                let ready = FONTS_AHEAD.lock().ok().and_then(|mut h| h.take()).and_then(|h| h.join().ok());
                let fonts = ready.unwrap_or_else(|| {
                    FontSystem::new_with_locale_and_db(
                        crate::font_index::locale(),
                        crate::font_index::database(),
                    )
                });
                (
                    std::rc::Rc::new(std::cell::RefCell::new(fonts)),
                    std::rc::Rc::new(std::cell::RefCell::new(SwashCache::new())),
                )
            })
            .clone()
    })
}

/// Everything a renderer draws WITH that does not depend on its surface's
/// size: built once on the shared device for one surface format.
#[derive(Clone)]
struct Pipelines {
    format: wgpu::TextureFormat,
    globals_layout: wgpu::BindGroupLayout,
    shadow_pipeline: wgpu::RenderPipeline,
    rect_pipeline: wgpu::RenderPipeline,
    icon_pipeline: wgpu::RenderPipeline,
    icon_bind_layout: wgpu::BindGroupLayout,
    icon_sampler: wgpu::Sampler,
    blit_pipeline: wgpu::RenderPipeline,
    blit_layout: wgpu::BindGroupLayout,
    blit_sampler: wgpu::Sampler,
    box_backdrop_pipeline: wgpu::RenderPipeline,
    box_erase_pipeline: wgpu::RenderPipeline,
    blur_pipeline_h: wgpu::RenderPipeline,
    blur_pipeline_v: wgpu::RenderPipeline,
}

thread_local! {
    static SHARED_PIPELINES: std::cell::RefCell<Option<Pipelines>> =
        const { std::cell::RefCell::new(None) };
    /// Renderers live on the event loop's thread; so does the GPU they share.
    static SHARED_GPU: std::cell::RefCell<Option<SharedGpu>> =
        const { std::cell::RefCell::new(None) };
}

/// What [`Renderer::render`] did with a frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Frame {
    /// Drawn and presented (the present commits the surface).
    Presented,
    /// It shows exactly what the last presented frame does, so nothing was
    /// drawn, the surface was NOT committed, and no frame request was made
    /// (`before_present` did not run): no callback is coming for it.
    Unchanged,
}

pub struct Renderer {
    /// THE WORDS' COLOURS ARE LINEAR here, as the rects' are: converted to
    /// the sRGB bytes the text renderer takes (glyphon, `ColorMode::Accurate`,
    /// reads sRGB). Golem Files' palette is linear throughout; handed over
    /// as it was, its words came out darker than designed (a light ink
    /// #e1d6d5 drawn #bfabaa — the legibility audit, 2026-10-23).
    pub labels_linear: bool,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    /// It draws on the shell's one GPU device ([`SharedGpu`]): what lets it
    /// move to another surface ([`Renderer::retarget`]).
    on_shared_gpu: bool,
    /// Its surface is lost ([`SurfaceLost`]): nothing is drawn until
    /// [`Renderer::retarget`] gives it a new one.
    lost: bool,
    /// Sustained ambient animation must be frame-throttled: true for a
    /// software adapter (llvmpipe — every frame costs real cores). The GL
    /// backend no longer is: its present doesn't block since `NoVblankWait`.
    /// See [`Renderer::needs_frame_throttle`] and the constructor's note
    /// (F12 / Golem #40).
    frame_throttle: bool,
    /// Pace frames by the GPU (see [`Renderer::gpu_ready`]): true on every
    /// hardware adapter (the software one has the fixed throttle instead). `gpu_busy` is set at submit and cleared when the GPU reports
    /// the frame's work done.
    pace_by_gpu: bool,
    gpu_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Physical pixels per logical pixel: the output's fractional scale (see
    /// `fractional.rs`), or the integer `render_scale` supersample without
    /// that protocol. `config.width/height` are physical (`logical × scale`);
    /// geometry is authored in logical px and scaled up automatically (see
    /// [`Renderer::render`]).
    scale: f32,

    globals_buf: wgpu::Buffer,
    globals_bind: wgpu::BindGroup,
    shadow_pipeline: wgpu::RenderPipeline,
    rect_pipeline: wgpu::RenderPipeline,

    /// Fullscreen textured-quad pipeline (copies the offscreen scene to the
    /// screen, see [`FrostTargets`]).
    blit_pipeline: wgpu::RenderPipeline,
    blit_layout: wgpu::BindGroupLayout,
    blit_sampler: wgpu::Sampler,
    /// Frosted-glass backdrop for the open box: samples the blurred scene
    /// over the box region (shares `blit_layout`).
    box_backdrop_pipeline: wgpu::RenderPipeline,
    /// Clears the box region to transparent (× (1−coverage)) before the
    /// backdrop fill, so the frost replaces the base instead of stacking.
    box_erase_pipeline: wgpu::RenderPipeline,
    /// The three full-surface textures a frosted box needs (see
    /// [`FrostTargets`]) — only while a box is open. A frame without one is
    /// drawn straight into the swapchain image.
    ///
    /// They used to exist for the life of every renderer, and every frame of
    /// every surface was drawn into the offscreen one and copied across: two
    /// full-surface passes for a hover on the dock, on surfaces (OPTIONS bar,
    /// deck) whose scenes never open a box at all.
    frost: Option<FrostTargets>,
    blur_pipeline_h: wgpu::RenderPipeline,
    blur_pipeline_v: wgpu::RenderPipeline,

    icon_pipeline: wgpu::RenderPipeline,
    icon_bind_layout: wgpu::BindGroupLayout,
    icon_sampler: wgpu::Sampler,
    /// Bind group over the icon texture array; `None` until the indexer
    /// delivers icons.
    icon_bind: Option<wgpu::BindGroup>,
    /// The icon texture array itself, kept for per-layer updates of the
    /// dynamic package icons; layer count includes the reserved tail.
    icon_texture: Option<wgpu::Texture>,
    /// A MOVING PICTURE (`Scene::video`): one texture written whole at each
    /// frame (no mips: shown at its size), its bind group, its size, and a
    /// count of the frames written (what the damage sees change).
    video_texture: Option<wgpu::Texture>,
    video_bind: Option<wgpu::BindGroup>,
    video_size: (u32, u32),
    video_gen: u64,
    icon_layer_count: u32,
    /// The most layers the array may grow to (its content + the reserved
    /// tail).
    icon_layer_cap: u32,
    /// Grow the icon array to its cap in one go: on the GL backend a
    /// growth is a new texture, its zero fill and a copy of every layer —
    /// 400 ms a time on a Haswell iGPU (the MacBook, 2026-10-29) — so it
    /// happens once there, not once per sixteen layers.
    grow_whole: bool,

    /// The shell's ONE font system and glyph-image cache (see
    /// [`shared_text`]): the same on every renderer.
    font_system: SharedFonts,
    swash: SharedSwash,
    text_viewport: Viewport,
    text_atlas: TextAtlas,
    text_renderer: TextRenderer,
    /// Shaped label buffers, keyed by label text; invalidated when a
    /// new app set arrives via [`Renderer::set_icons`].
    label_cache: std::collections::HashMap<String, TextBuffer>,
    /// For each cached label: the width it was shaped within (physical px),
    /// whether it fit on one line, and that line's width — its key has no
    /// width, so one shaped narrower must not be reused wider (a file's name
    /// shaped while its window was still small stayed cut at its first
    /// hyphen, "h-", on the Acer: 2026-10-17).
    label_fit: std::collections::HashMap<String, (f32, bool, f32)>,
    /// Shaped uncached labels, reused while their text stays the same.
    volatile: std::collections::HashMap<String, VolatileLabel>,
    frame_no: u64,
    /// Accumulated render time — only advances while frames are drawn, so
    /// there are no phase jumps when the dock hides and reappears.
    anim_time: f32,
    /// The glass's own light (its iridescent edges) stands still this
    /// frame: `hold_lights`.
    lights_held: bool,
    /// What this surface is to Controls → Rounded corners (`corners.rs`):
    /// its corners are drawn times that part's roundness. None: as made.
    part: Option<crate::corners::Part>,
    last_render: Option<std::time::Instant>,

    /// Work out what each frame changed (see [`crate::damage`]): a frame
    /// that changed nothing is not drawn at all. Off with
    /// `WAVERUNNER_FULL_DAMAGE=1` (every frame drawn, presented whole).
    track_damage: bool,
    /// …and say so in the present (the Vulkan and GL backends can pass it
    /// on).
    present_damage: bool,
    /// The tiles of the frame last presented. `None` until one is, and after
    /// anything that makes the next image new as a whole (a resize, a scale
    /// change, a rebuilt swapchain): that present damages everything.
    damage_prev: Option<crate::damage::TileMap>,
    /// The map the next frame is worked out in (the allocation is reused).
    damage_cur: crate::damage::TileMap,
    /// What an icon draw's pixels depend on besides its instance: the array
    /// it samples (`icon_epoch`, bumped when the array is replaced) and the
    /// layer's own content (`icon_layer_gen`, bumped when it is rewritten).
    icon_epoch: u64,
    icon_layer_gen: Vec<u32>,
    /// Icon chains of the app set not written into their layers yet (see
    /// [`Renderer::set_icons`]): `(layer, chain)`, written a few per frame.
    icon_backlog: std::collections::VecDeque<(u32, Vec<u8>)>,
    /// `WAVERUNNER_DAMAGE_CHECK=1` (see [`DamageCheck`]).
    damage_check: Option<DamageCheck>,
    /// A CAPTURE under way ([`Renderer::capture`]): the frame is drawn into
    /// this readable texture instead of the surface's, and not presented.
    capture: Option<CheckTarget>,
}

/// The damage, verified: with `WAVERUNNER_DAMAGE_CHECK=1` every frame is
/// composed into a texture of its own, read back and compared with the frame
/// before. A pixel that changed outside the frame's damage would have stayed
/// stale on screen — it is logged and counted (`debug-perf`). Slow (a
/// readback per frame); for test runs.
#[derive(Default)]
struct DamageCheck {
    target: Option<CheckTarget>,
    /// The previous frame's pixels, rows tightly packed, and its size.
    prev: Vec<u8>,
    prev_size: (u32, u32),
    /// `WAVERUNNER_DAMAGE_CHECK=paths`: a frame drawn straight into its
    /// target is ALSO drawn the two-step way (offscreen, then copied across,
    /// as every frame was before round 3) into `two_step`, and the two must
    /// come out the same, pixel for pixel.
    paths: bool,
    two_step: Option<(CheckTarget, wgpu::TextureView, wgpu::BindGroup)>,
    /// Whether this frame has a two-step twin to compare.
    twin: bool,
}

struct CheckTarget {
    width: u32,
    height: u32,
    tex: wgpu::Texture,
    view: wgpu::TextureView,
    bind: wgpu::BindGroup,
    buf: wgpu::Buffer,
    /// Bytes per row in `buf` (wgpu pads rows to 256).
    stride: u32,
}

/// What a draw's pixels depend on besides its own instance data — the
/// uniforms its shader reads. Folded into its hash (see [`crate::damage`]).
struct FrameDeps {
    /// Every rect and icon fades with the scene's alpha.
    fade: u64,
    /// The glass material's edge lights move with time and the pointer.
    lights: u64,
    /// The banner blister takes its neck from the globals (when it is on).
    neck: Option<u64>,
    /// Icons: the corner shape, the array and its layers.
    icons: u64,
}

/// The glass material's lights (rounded_rect.wgsl: the iridescent rim within
/// 30 px of the edge, the pointer's edge reflection falling off as
/// exp(-d²/100)) reach this far in from a glass rect's edges, logical px.
/// Beyond it — 0.06·exp(-20) — the material is the instance's alone.
const GLASS_LIGHT_BAND: f32 = 45.0;

const KIND_SHADOW: u64 = 1;
const KIND_RECT: u64 = 2;
const KIND_ICON: u64 = 3;
const KIND_BACKDROP: u64 = 4;
const KIND_LABEL: u64 = 5;

/// A grid's clip as the scissor rectangle it is drawn under (physical px:
/// x, y, width, height), or `None` when nothing of it is on the surface.
fn scissor_of(clip: &crate::content::Rect, scale: f32, w: u32, h: u32) -> Option<[u32; 4]> {
    // Scissor rects address the physical framebuffer; the clip is logical,
    // so scale it up.
    let sx = ((clip.x.max(0.0) * scale) as u32).min(w);
    let sy = ((clip.y.max(0.0) * scale) as u32).min(h);
    let sw = ((clip.w * scale) as u32).min(w - sx);
    let sh = (((clip.y + clip.h) * scale).min(h as f32) as u32).saturating_sub(sy);
    (sw != 0 && sh != 0).then_some([sx, sy, sw, sh])
}

/// A pixel box cut to a scissor rectangle.
fn cut(b: [f32; 4], clip: Option<[u32; 4]>) -> [f32; 4] {
    match clip {
        Some([sx, sy, sw, sh]) => [
            b[0].max(sx as f32),
            b[1].max(sy as f32),
            b[2].min((sx + sw) as f32),
            b[3].min((sy + sh) as f32),
        ],
        None => b,
    }
}

fn clip_hash(h: u64, clip: Option<[u32; 4]>) -> u64 {
    match clip {
        Some(c) => crate::damage::hash_bytes(h, bytemuck::bytes_of(&c)),
        None => h,
    }
}

fn mark_shadow(tiles: &mut crate::damage::TileMap, s: &ShadowInstance, scale: f32) {
    // edge_shadow.wgsl: the quad is the rect grown by `blur + 2`; it reads
    // no uniform but the screen size.
    let m = s.blur + 2.0;
    tiles.mark(
        [
            (s.rect_min[0] - m) * scale,
            (s.rect_min[1] - m) * scale,
            (s.rect_max[0] + m) * scale,
            (s.rect_max[1] + m) * scale,
        ],
        crate::damage::hash_bytes(KIND_SHADOW, bytemuck::bytes_of(s)),
    );
}

fn mark_rect(
    tiles: &mut crate::damage::TileMap,
    r: &RectInstance,
    clip: Option<[u32; 4]>,
    scale: f32,
    deps: &FrameDeps,
) {
    // rounded_rect.wgsl: the quad is the rect grown by 1 px.
    let b = cut(
        [
            (r.rect_min[0] - 1.0) * scale,
            (r.rect_min[1] - 1.0) * scale,
            (r.rect_max[0] + 1.0) * scale,
            (r.rect_max[1] + 1.0) * scale,
        ],
        clip,
    );
    let h = clip_hash(
        crate::damage::hash_bytes(deps.fade ^ KIND_RECT, bytemuck::bytes_of(r)),
        clip,
    );
    // The shader's own three ways, in its order: the blister (needs the
    // neck), a solid fill, the glass material.
    match deps.neck {
        Some(neck) if (r.glass - 2.0).abs() < 0.5 => tiles.mark(b, crate::damage::mix(h, neck)),
        _ if r.glass < 0.5 => tiles.mark(b, h),
        _ => {
            let band = GLASS_LIGHT_BAND;
            let inner = [
                (r.rect_min[0] + band) * scale,
                (r.rect_min[1] + band) * scale,
                (r.rect_max[0] - band) * scale,
                (r.rect_max[1] - band) * scale,
            ];
            tiles.mark_split(b, inner, h, crate::damage::mix(h, deps.lights));
        }
    }
}

fn mark_icon(
    tiles: &mut crate::damage::TileMap,
    i: &IconInstance,
    clip: Option<[u32; 4]>,
    scale: f32,
    deps: &FrameDeps,
    layer_gen: &[u32],
) {
    // icon.wgsl: the quad is the rect itself (a turned one reaches out to
    // its half diagonal round its middle).
    let reach = if i.rot == 0.0 {
        0.0
    } else {
        let (w, h) = (i.rect_max[0] - i.rect_min[0], i.rect_max[1] - i.rect_min[1]);
        ((w * w + h * h).sqrt() - w.min(h)) / 2.0
    };
    let b = cut(
        [
            (i.rect_min[0] - reach) * scale,
            (i.rect_min[1] - reach) * scale,
            (i.rect_max[0] + reach) * scale,
            (i.rect_max[1] + reach) * scale,
        ],
        clip,
    );
    let gen = layer_gen.get((i.layer & !(crate::content::PICTURE | crate::content::WALL)) as usize).copied().unwrap_or(0);
    let h = crate::damage::hash_bytes(deps.icons ^ KIND_ICON, bytemuck::bytes_of(i));
    tiles.mark(b, clip_hash(crate::damage::mix(h, u64::from(gen)), clip));
}

/// What the open box's frosted glass is made from (see [`Renderer::frost`]):
/// the base scene, drawn offscreen so it can be sampled, and the separable
/// Gaussian's ping-pong pair — scene → `a` (horizontal) → `b` (vertical); the
/// box's backdrop samples `b`. Same size and format as the swapchain.
struct FrostTargets {
    scene_view: wgpu::TextureView,
    scene_bind: wgpu::BindGroup,
    a_view: wgpu::TextureView,
    a_bind: wgpu::BindGroup,
    b_view: wgpu::TextureView,
    b_bind: wgpu::BindGroup,
}

/// Begin a pass that clears `view` to transparent.
fn clear_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    label: &'static str,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
    })
}

/// Build one full-surface colour target (texture + view + a bind group to
/// sample it with) at `width`×`height`: the offscreen scene, or a blur target.
fn make_scene_target(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::BindGroup) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("waverunner.scene-tex"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("waverunner.blit-bind"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });
    (tex, view, bind)
}

/// The damage check's frame: a colour target like the scene's that can also
/// be copied out, and the buffer it is copied into.
fn make_check_target(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
) -> CheckTarget {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("waverunner.damage-check"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("waverunner.damage-check"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let stride = (width.max(1) * 4).div_ceil(align) * align;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("waverunner.damage-check"),
        size: u64::from(stride) * u64::from(height.max(1)),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    CheckTarget {
        width,
        height,
        tex,
        view,
        bind,
        buf,
        stride,
    }
}

/// Tell the Vulkan loader which driver to load: the compositor's card's.
///
/// On a laptop with two GPUs the loader opens EVERY installed driver to
/// enumerate adapters, and NVIDIA's initialises its card to answer — 0.85 s
/// at every start of the shell, with the discrete GPU woken for nothing
/// (dev box, 2026-10-29: the adapter answered at 0.92 s with both drivers,
/// at 0.04 s with Intel's alone). The shell only ever draws on the card the
/// compositor draws on (`dmabuf::compositor_card`), so that card's driver is
/// named in `VK_DRIVER_FILES` (and its older spelling) before any Vulkan
/// call — unless the owner set either already. A card whose driver has no
/// Vulkan file here is left to the loader as before; a wrong pick costs
/// nothing but the GL fallback `Renderer::new` already has.
pub(crate) fn pin_vulkan_driver() {
    if std::env::var_os("VK_DRIVER_FILES").is_some() || std::env::var_os("VK_ICD_FILENAMES").is_some() {
        return;
    }
    let Some(card) = crate::dmabuf::compositor_card() else {
        return;
    };
    let Some(name) = card.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let driver = std::fs::read_link(format!("/sys/class/drm/{name}/device/driver"))
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let icd: &[&str] = match driver.as_str() {
        "i915" | "xe" => &["intel_icd", "intel_hasvk_icd"],
        "amdgpu" | "radeon" => &["radeon_icd"],
        "nvidia" => &["nvidia_icd"],
        "nouveau" => &["nouveau_icd"],
        "virtio-pci" | "virtio_gpu" => &["virtio_icd"],
        _ => return,
    };
    let dirs = ["/run/opengl-driver/share/vulkan/icd.d", "/usr/share/vulkan/icd.d", "/etc/vulkan/icd.d"];
    let mut files: Vec<String> = Vec::new();
    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        for e in rd.flatten() {
            let file = e.file_name().to_string_lossy().into_owned();
            if icd.iter().any(|i| file.starts_with(i)) && file.ends_with(".json") {
                files.push(e.path().to_string_lossy().into_owned());
            }
        }
        if !files.is_empty() {
            break;
        }
    }
    if files.is_empty() {
        return;
    }
    let list = files.join(":");
    // SAFETY: called before any other thread exists (see `main`).
    unsafe {
        std::env::set_var("VK_DRIVER_FILES", &list);
        std::env::set_var("VK_ICD_FILENAMES", &list);
    }
    // (Said once the log exists: `main` reads this after it set logging up.)
    let _ = PINNED_DRIVER.set(format!("{name} ({driver}): {list}"));
}

/// What [`pin_vulkan_driver`] chose, for the log.
pub(crate) static PINNED_DRIVER: std::sync::OnceLock<String> = std::sync::OnceLock::new();

impl Renderer {
    /// Create the wgpu device and configure the swapchain against an
    /// already-configured layer surface of `width` x `height` physical
    /// (buffer) pixels. `scale` is physical pixels per logical pixel:
    /// physical = logical × scale (fractional on the viewport path).
    pub fn new(
        conn: &Connection,
        wl_surface: &WlSurface,
        width: u32,
        height: u32,
        scale: f32,
    ) -> anyhow::Result<Self> {
        Self::new_with(conn, wl_surface, width, height, scale, None)
    }

    /// [`Renderer::new`] on a GPU opened ahead (`warm_gpu`), when there is
    /// one for this surface.
    pub fn new_with(
        conn: &Connection,
        wl_surface: &WlSurface,
        width: u32,
        height: u32,
        scale: f32,
        warm: Option<WarmGpu>,
    ) -> anyhow::Result<Self> {
        let t_start = Instant::now();
        // Held for the whole setup: the GL path initializes its EGL display
        // in create_surface, not Instance::new. See `NoVblankWait`.
        let _no_vblank_wait = NoVblankWait::arm();
        let display = NonNull::new(conn.backend().display_ptr().cast())
            .ok_or_else(|| anyhow!("null wl_display"))?;
        let window = NonNull::new(wl_surface.id().as_ptr().cast())
            .ok_or_else(|| anyhow!("null wl_surface"))?;

        // A LADDER, not a single attempt (F8): the machine that cannot
        // present through its Vulkan path must still get a shell. Venus
        // (Vulkan passthrough in the VM) gave us a surface with NO adapter,
        // and one failed attempt used to be fatal. Each rung is tried in
        // turn and the reason for the previous one is logged.
        // ONE GPU device for every surface of the shell (see [`SharedGpu`]):
        // the first renderer walks the adapter ladder and opens the device,
        // the others draw on it.
        let warm_pipes = warm.as_ref().and_then(|w| w.pipelines.clone());
        let mut warm = warm;
        let warm_icon = warm.as_mut().and_then(|w| w.icon_texture.take());
        // (One surface for the wl_surface: with a GPU opened ahead, its.)
        let reuse = if warm.is_some() { None } else { SHARED_GPU.with(|g| g.borrow().clone()) }.and_then(|g| {
            let surface = unsafe {
                g.instance
                    .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                        raw_display_handle: RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
                            display,
                        )),
                        raw_window_handle: RawWindowHandle::Wayland(WaylandWindowHandle::new(
                            window,
                        )),
                    })
            }
            .map_err(|e| tracing::warn!("renderer: no surface on the shared GPU: {e}"))
            .ok()?;
            if !g.adapter.is_surface_supported(&surface) {
                tracing::warn!("renderer: the shared GPU cannot present to this surface");
                return None;
            }
            tracing::info!(
                "renderer: sharing the GPU device ({})",
                g.adapter.get_info().name
            );
            Some((surface, g.adapter, g.device, g.queue))
        });
        let (surface, adapter, device, queue, on_shared_gpu) = if let Some(w) = warm {
            tracing::info!("renderer: on the GPU opened ahead ({})", w.adapter.get_info().name);
            let shared = SHARED_GPU.with(|g| {
                let mut g = g.borrow_mut();
                if g.is_none() {
                    *g = Some(SharedGpu {
                        instance: w.instance,
                        adapter: w.adapter.clone(),
                        device: w.device.clone(),
                        queue: w.queue.clone(),
                    });
                    true
                } else {
                    false
                }
            });
            (w.surface, w.adapter, w.device, w.queue, shared)
        } else if let Some(reuse) = reuse {
            (reuse.0, reuse.1, reuse.2, reuse.3, true)
        } else {
            let Opened {
                instance: live_instance,
                surface,
                adapter,
                device,
                queue,
            } = open_gpu(display, window)?;
            let shared = SHARED_GPU.with(|g| {
                let mut g = g.borrow_mut();
                // A renderer that could not use the shared device keeps its
                // own; the shared one stays what the others draw on.
                if g.is_none() {
                    *g = Some(SharedGpu {
                        instance: live_instance,
                        adapter: adapter.clone(),
                        device: device.clone(),
                        queue: queue.clone(),
                    });
                    true
                } else {
                    false
                }
            });
            (surface, adapter, device, queue, shared)
        };
        let t_device = Instant::now();
        let software = adapter.get_info().device_type == wgpu::DeviceType::Cpu;
        // Only a software adapter gets the fixed throttle: every frame there
        // costs real cores. The GL backend used to be throttled too (100 ms a
        // frame), because Mesa's EGL/Wayland swap blocked the loop until the
        // compositor's frame callback (Golem #40, the ASUS 2026-09-09).
        // `NoVblankWait` removed that wait, and the fixed 10 fps had become the
        // problem: every animation the pointer didn't start (Super+Space, F4,
        // the install ring) crawled on GL machines only (Max, 2026-09-29: "on
        // the thinkpad it works amazingly… on the macbook, it is not the
        // same"). But unthrottled, an old iGPU saturates (the MacBook's HD 5000
        // sat at 97-100% busy through an open), frames queue in the driver, and
        // the loop stalls up to 1.8 s again. So GL is paced by the GPU itself:
        // a new frame starts only when the previous one's GPU work is done
        // (`gpu_ready`), the smoothest rate the machine can actually deliver,
        // and the loop never waits on it.
        let frame_throttle = software;
        //
        // Vulkan needs the same pacing (2026-09-30): when the GPU saturates,
        // `get_current_texture` waits for a free image, again on the event
        // loop. On Max's Lenovo (Iris Xe, 3200x2000 at 165 Hz) the loop
        // went silent for 11.9 s while the settings panel animated, and every
        // Super+Space queued behind it ("my dock still gets stuck/confused").
        // The ThinkPad's GPU has headroom, so it never showed there. So every
        // hardware adapter is paced by the GPU; a fast GPU finishes each frame
        // long before the next, so pacing costs it nothing.
        let pace_by_gpu = !software;
        // The Vulkan and GL backends can pass a present's damage on (see
        // `third_party/wgpu-hal`).
        let track_damage = std::env::var_os("WAVERUNNER_FULL_DAMAGE").is_none();
        let present_damage = track_damage
            && matches!(
                adapter.get_info().backend,
                wgpu::Backend::Vulkan | wgpu::Backend::Gl
            );

        let caps = surface.get_capabilities(&adapter);
        // Transparency requires a premultiplied compositing mode.
        let alpha_mode = if caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            wgpu::CompositeAlphaMode::PreMultiplied
        } else if adapter.get_info().backend == wgpu::Backend::Gl {
            // wgpu's GL backend always REPORTS Opaque (a `//TODO` in
            // wgpu-hal), but on Wayland the EGL config has 8 alpha bits, the
            // buffers go out as ARGB8888 and the compositor blends them:
            // the bar and the dock's glass are translucent. Measured over an
            // orange wallpaper on the ASUS X550LC (Haswell, GL), 2026-10-02,
            // identical to the same chip on Vulkan. Nothing to warn about.
            tracing::debug!(
                "GL reports {:?}; its Wayland buffers carry alpha",
                caps.alpha_modes
            );
            caps.alpha_modes[0]
        } else {
            tracing::warn!(
                "premultiplied alpha unsupported, transparency may be wrong: {:?}",
                caps.alpha_modes
            );
            caps.alpha_modes[0]
        };
        let format = caps
            .formats
            .first()
            .copied()
            .ok_or_else(|| anyhow!("surface reports no formats"))?;
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width,
            height,
            present_mode: wgpu::PresentMode::Mailbox,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: vec![],
        };
        let config = if caps.present_modes.contains(&config.present_mode) {
            config
        } else {
            wgpu::SurfaceConfiguration {
                present_mode: wgpu::PresentMode::Fifo,
                ..config
            }
        };
        surface.configure(&device, &config);
        crate::perf::mark("surface configured");

        // Group 0: globals (screen size + animation alpha).
        let globals_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("waverunner.globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Shaders, pipelines, layouts and samplers: built ONCE per GPU device
        // and format ([`Pipelines`]); every later renderer on the shared
        // device clones the handles instead of compiling the same five
        // shaders and eight pipelines again.
        let format = config.format;
        let cached = SHARED_PIPELINES
            .with(|p| p.borrow().clone())
            .filter(|p| on_shared_gpu && p.format == format)
            .or_else(|| warm_pipes.filter(|p| p.format == format));
        let pipes = match cached {
            Some(pipes) => pipes,
            None => build_pipelines(&device, format),
        };
        if on_shared_gpu {
            SHARED_PIPELINES.with(|p| {
                let mut p = p.borrow_mut();
                if p.is_none() {
                    *p = Some(pipes.clone());
                }
            });
        }
        let Pipelines {
            format: _,
            globals_layout,
            shadow_pipeline,
            rect_pipeline,
            icon_pipeline,
            icon_bind_layout,
            icon_sampler,
            blit_pipeline,
            blit_layout,
            blit_sampler,
            box_backdrop_pipeline,
            box_erase_pipeline,
            blur_pipeline_h,
            blur_pipeline_v,
        } = pipes;
        let globals_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("waverunner.globals"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals_buf.as_entire_binding(),
            }],
        });

        // Text stack (glyphon).
        // One font database for every renderer, remembered between runs
        // (crate::font_index): the cold scan was the slowest part of a start
        // on a spinning disk.
        crate::perf::mark("pipelines");
        let (font_system, swash) = shared_text();
        crate::perf::mark("fonts");
        let text_cache = TextCache::new(&device);
        let text_viewport = Viewport::new(&device, &text_cache);
        let t_pipelines = Instant::now();
        let mut text_atlas = TextAtlas::new(&device, &queue, &text_cache, format);
        let text_renderer = TextRenderer::new(
            &mut text_atlas,
            &device,
            wgpu::MultisampleState::default(),
            None,
        );

        tracing::info!(
            "renderer: ready in {} ms (device {}, pipelines {}, the rest {})",
            t_start.elapsed().as_millis(),
            t_device.duration_since(t_start).as_millis(),
            t_pipelines.duration_since(t_device).as_millis(),
            t_pipelines.elapsed().as_millis()
        );
        let mut renderer = Self {
            labels_linear: false,
            surface,
            device,
            queue,
            config,
            on_shared_gpu,
            lost: false,
            frame_throttle,
            pace_by_gpu,
            grow_whole: adapter.get_info().backend == wgpu::Backend::Gl,
            gpu_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            scale: if scale > 0.0 { scale } else { 1.0 },
            globals_buf,
            globals_bind,
            shadow_pipeline,
            rect_pipeline,
            blit_pipeline,
            blit_layout,
            blit_sampler,
            box_backdrop_pipeline,
            box_erase_pipeline,
            frost: None,
            blur_pipeline_h,
            blur_pipeline_v,
            icon_pipeline,
            icon_bind_layout,
            icon_sampler,
            icon_bind: None,
            icon_texture: None,
            video_texture: None,
            video_bind: None,
            video_size: (0, 0),
            video_gen: 0,
            icon_layer_count: 0,
            icon_layer_cap: 0,
            font_system,
            swash,
            text_viewport,
            text_atlas,
            text_renderer,
            label_cache: std::collections::HashMap::new(),
            label_fit: std::collections::HashMap::new(),
            volatile: std::collections::HashMap::new(),
            frame_no: 0,
            anim_time: 0.0,
            lights_held: false,
            part: None,
            last_render: None,
            track_damage,
            present_damage,
            damage_prev: None,
            damage_cur: crate::damage::TileMap::default(),
            icon_epoch: 0,
            icon_layer_gen: Vec::new(),
            icon_backlog: std::collections::VecDeque::new(),
            damage_check: std::env::var_os("WAVERUNNER_DAMAGE_CHECK").map(|v| DamageCheck {
                paths: v == "paths",
                ..DamageCheck::default()
            }),
            capture: None,
        };
        if let Some((texture, layers)) = warm_icon {
            // The icon array made ahead: the dock's first frame skips its making.
            renderer.icon_layer_cap = layers;
            renderer.bind_icon_texture(texture, layers);
        }
        Ok(renderer)
    }

    /// Handle a compositor-driven buffer size change (output scale change;
    /// the logical surface size itself is fixed by design).
    /// Draw on `wl_surface` from now on, keeping everything else: the
    /// pipelines, the icons, the labels. The dock called on another screen is
    /// a new surface there (`dock_screen.rs`), and building a renderer anew
    /// would upload every icon again. The old surface's swapchain goes here,
    /// so call it while that surface still lives.
    pub fn retarget(&mut self, conn: &Connection, wl_surface: &WlSurface) -> anyhow::Result<()> {
        if !self.on_shared_gpu {
            anyhow::bail!("it has a GPU device of its own");
        }
        let _no_vblank_wait = NoVblankWait::arm();
        let display = NonNull::new(conn.backend().display_ptr().cast())
            .ok_or_else(|| anyhow!("null wl_display"))?;
        let window = NonNull::new(wl_surface.id().as_ptr().cast())
            .ok_or_else(|| anyhow!("null wl_surface"))?;
        let surface = SHARED_GPU.with(|g| -> anyhow::Result<wgpu::Surface<'static>> {
            let g = g.borrow();
            let g = g.as_ref().ok_or_else(|| anyhow!("no shared GPU"))?;
            // SAFETY: as in `new` — live Wayland objects owned by App, which
            // drops the renderer first.
            let surface = unsafe {
                g.instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                    raw_display_handle: RawDisplayHandle::Wayland(WaylandDisplayHandle::new(display)),
                    raw_window_handle: RawWindowHandle::Wayland(WaylandWindowHandle::new(window)),
                })
            }?;
            if !g.adapter.is_surface_supported(&surface) {
                anyhow::bail!("the shared GPU cannot present to it");
            }
            Ok(surface)
        })?;
        surface.configure(&self.device, &self.config);
        self.surface = surface;
        self.lost = false;
        self.damage_prev = None;
        self.frost = None;
        Ok(())
    }

    /// A rig marks the surface lost by hand (`debug-gear surface-lose …`):
    /// the remake path, walked for real where the GPU cannot be made to
    /// lose one.
    pub(crate) fn lose_for_rig(&mut self) {
        tracing::warn!("renderer: the surface marked lost by hand (rig)");
        self.lost = true;
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == self.config.width && height == self.config.height {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        self.damage_prev = None;
        // The frost targets are rebuilt at the new size by the next frame
        // that needs them.
        self.frost = None;
    }

    /// Upload the icon texture array delivered by the indexer thread.
    /// `icons` holds one premultiplied RGBA8 `ICON_SIZE`² image per app.
    /// `RANK_HITS_MAX` + `PENDING_INSTALL_CAP` + `THUMB_CAP` +
    /// `MIN_THUMB_CAP` extra layers are reserved past the end, in that
    /// order: dynamic package-search icons, packages installing in the
    /// grid, file thumbnails, and minimized-window thumbnails
    /// ([`Renderer::update_icon_layer`]). `tail_used` layers of that tail
    /// are in use already (the caller's thumbnails, installs, …): the array
    /// is made with them, and never smaller than it was — grown for them
    /// after, it was a copy of the whole array (183 apps, 64 MB) right at
    /// landing (2026-10-29).
    /// `first`: the layers the dock shows (its pins, its figures) — uploaded
    /// now, before the box's; the first 32 by name were the box's and the
    /// dock's own icons came in over the following frames on a weak machine.
    pub fn set_icons(&mut self, icons: Vec<Vec<u8>>, tail_used: u32, first: &[u32]) {
        // New app set: previously shaped labels may be stale.
        self.label_cache.clear();
        self.label_fit.clear();
        let reserved = icon_reserved();
        // The array is made whole; the chains go in a few per frame. 183
        // apps are 64 MB of chains: written in one go they were one staging
        // flush and the loop deaf for 200–400 ms right as the shell came up
        // (2026-10-29). The most used go first (the set is sorted by use),
        // enough for the dock's own row; the rest follow over the next frames
        // (`drain_icon_backlog`), before the grid can be opened.
        const ICON_UPLOAD_NOW: usize = 32;
        let count = icons.len();
        self.icon_layer_cap = icon_layers(count + reserved);
        if self.grow_whole {
            // A whole array that fits (the one made ahead, say) is kept
            // whatever the cap: the cap grows to it.
            self.icon_layer_cap = self.icon_layer_cap.max(self.icon_layer_count);
        }
        let had = self.icon_layer_count.min(self.icon_layer_cap);
        let layers = if self.grow_whole {
            // (GL: the whole tail now, once — see `grow_whole`.)
            self.icon_layer_cap
        } else {
            icon_layers(count + tail_used as usize).min(self.icon_layer_cap).max(had)
        };
        self.icon_epoch += 1;
        self.icon_layer_gen.clear();
        self.icon_backlog.clear();
        // The array it has is kept when the set fits in it: a new one is an
        // allocation and a zero fill — 144 ms for 183 layers on the
        // MacBook's GL at every landing (2026-10-29). Its layers past the
        // set are not drawn; its reserved tail is written as before.
        let kept = self.icon_layer_count >= layers && self.icon_layer_count <= self.icon_layer_cap;
        crate::perf::mark("icon texture");
        let (texture, layers) = match self.icon_texture.take() {
            Some(texture) if kept => (texture, self.icon_layer_count),
            _ => (self.create_icon_texture(layers), layers),
        };
        crate::perf::mark("icons now");
        let mut icons: Vec<Option<Vec<u8>>> = icons.into_iter().map(Some).collect();
        let mut order: Vec<u32> = Vec::with_capacity(icons.len());
        for &i in first {
            if (i as usize) < icons.len() && !order.contains(&i) {
                order.push(i);
            }
        }
        order.extend((0..icons.len() as u32).filter(|i| !first.contains(i)));
        let mut order = order.into_iter();
        for i in order.by_ref().take(ICON_UPLOAD_NOW) {
            if let Some(chain) = icons[i as usize].take() {
                write_icon_chain(&self.queue, &texture, i, &chain);
            }
        }
        self.icon_backlog
            .extend(order.filter_map(|i| icons[i as usize].take().map(|chain| (i, chain))));
        crate::perf::mark("icons bind");
        self.bind_icon_texture(texture, layers);
        crate::perf::mark("icons bound");
    }

    /// Write up to `n` of the app set's chains still waiting (see
    /// [`Renderer::set_icons`]). True when any was written.
    pub fn drain_icon_backlog(&mut self, n: usize) -> bool {
        let Some(texture) = &self.icon_texture else {
            self.icon_backlog.clear();
            return false;
        };
        let mut wrote = false;
        for _ in 0..n {
            let Some((layer, chain)) = self.icon_backlog.pop_front() else {
                break;
            };
            if layer >= self.icon_layer_count {
                continue;
            }
            write_icon_chain(&self.queue, texture, layer, &chain);
            let at = layer as usize;
            if self.icon_layer_gen.len() <= at {
                self.icon_layer_gen.resize(at + 1, 0);
            }
            self.icon_layer_gen[at] = self.icon_layer_gen[at].wrapping_add(1);
            wrote = true;
        }
        wrote
    }

    /// Chains of the app set still to be written.
    pub fn icon_backlog_pending(&self) -> bool {
        !self.icon_backlog.is_empty()
    }

    /// Allocate an **empty** icon array of exactly `layers` layers, each to be
    /// filled later by [`Renderer::update_icon_layer`].
    ///
    /// For surfaces that stream layers in one at a time — the STAGE deck — and
    /// size their need up front. [`Renderer::set_icons`] would be wrong for
    /// them twice over: it reserves the dock's 97 extra layers (~34MB of
    /// texture the deck can never address), and growing by one means
    /// reallocating and re-uploading the whole array. Pre-sized, an arriving
    /// thumbnail is only ever a single-layer write.
    pub fn alloc_icon_array(&mut self, layers: u32) {
        self.upload_icon_array(layers as usize, 0, std::iter::empty());
    }

    /// An icon array that may hold up to `cap` layers, made small and
    /// grown as layers are written (a surface that may hold many pictures
    /// and mostly holds a few).
    pub fn alloc_icon_array_upto(&mut self, cap: u32) {
        self.upload_icon_array(2, (cap as usize).saturating_sub(2), std::iter::empty());
    }

    /// Shared core: (re)allocate the icon texture array with `count + reserved`
    /// layers, write each chain to its layer, and rebuild the sampler bind group.
    fn upload_icon_array<'a>(
        &mut self,
        count: usize,
        reserved: usize,
        chains: impl Iterator<Item = &'a Vec<u8>>,
    ) {
        // The RESERVED layers are not allocated up front: they are the
        // dock's slots for search hits, pending installs, file thumbnails and
        // minimized windows — 113 layers, ~39 MB of GPU memory, mostly never
        // written. The array is made for what it holds and grows when a
        // reserved layer is first written ([`Self::update_icon_layer`]).
        let layers = icon_layers(count);
        self.icon_layer_cap = icon_layers(count + reserved);
        // A new array: every icon draw may show something else now.
        self.icon_epoch += 1;
        self.icon_layer_gen.clear();
        let texture = self.create_icon_texture(layers);
        for (i, chain) in chains.enumerate() {
            write_icon_chain(&self.queue, &texture, i as u32, chain);
        }
        self.bind_icon_texture(texture, layers);
    }

    fn create_icon_texture(&self, layers: u32) -> wgpu::Texture {
        make_icon_texture(&self.device, layers)
    }

    fn bind_icon_texture(&mut self, texture: wgpu::Texture, layers: u32) {
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        self.icon_bind = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("waverunner.icons"),
            layout: &self.icon_bind_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.icon_sampler),
                },
            ],
        }));
        self.icon_layer_count = layers;
        self.icon_texture = Some(texture);
    }

    /// The moving picture's next frame: `w`×`h` premultiplied RGBA.
    pub fn set_video_frame(&mut self, w: u32, h: u32, rgba: &[u8]) {
        if rgba.len() < (w * h * 4) as usize || w == 0 || h == 0 {
            return;
        }
        if self.video_size != (w, h) || self.video_texture.is_none() {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("waverunner.video"),
                // TWO layers, one used: read as an array (the icon pipeline's
                // way), a one-layer texture is a plain 2D one to OpenGL — no
                // views there — and the GL path (the MacBook's crocus) drew
                // the video enlarged and cut (2026-10-17). Two make it an
                // array everywhere.
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 2 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            });
            self.video_bind = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("waverunner.video"),
                layout: &self.icon_bind_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.icon_sampler) },
                ],
            }));
            self.video_texture = Some(texture);
            self.video_size = (w, h);
        }
        if let Some(texture) = &self.video_texture {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &rgba[..(w * h * 4) as usize],
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
            self.video_gen += 1;
        }
    }

    /// Let the moving picture go.
    pub fn drop_video(&mut self) {
        self.video_texture = None;
        self.video_bind = None;
        self.video_size = (0, 0);
    }

    /// Make the icon array hold at least `need` layers (within its cap),
    /// keeping what is in it: the old layers are copied on the GPU.
    fn grow_icon_array(&mut self, need: u32) {
        let Some(old) = self.icon_texture.take() else {
            return;
        };
        let had = self.icon_layer_count;
        // A step at a time, not a layer at a time: one copy per burst of
        // new thumbnails rather than one per thumbnail.
        let layers = if self.grow_whole {
            self.icon_layer_cap
        } else {
            icon_layers(need.max(had + ICON_GROW_STEP) as usize).min(self.icon_layer_cap)
        };
        let texture = self.create_icon_texture(layers);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("waverunner.icons-grow"),
            });
        for mip in 0..ICON_MIPS {
            let size = (ICON_SIZE >> mip).max(1);
            let at = |texture| wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: mip,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            };
            encoder.copy_texture_to_texture(
                at(&old),
                at(&texture),
                wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: had,
                },
            );
        }
        self.queue.submit(Some(encoder.finish()));
        self.bind_icon_texture(texture, layers);
    }

    /// Width in pixels of `text` shaped at `font_px` — the same family
    /// and shaping the labels render with, so the search caret can sit
    /// exactly after the glyphs instead of guessing from char counts.
    /// Whether sustained ambient animation must be frame-throttled to keep
    /// the single-threaded event loop responsive — true on a software
    /// adapter (see the `frame_throttle` field).
    /// The output's scale changed (fractional scaling): physical pixels per
    /// logical pixel from now on. Pair with [`Renderer::resize`].
    pub fn set_scale(&mut self, scale: f32) {
        if scale > 0.0 && scale != self.scale {
            self.scale = scale;
            // Cached labels were shaped at the OLD physical size (metrics x
            // scale). Their keys carry the scale now (2026-12-16), so none is
            // served at the new one; they are only dropped, as nothing asks
            // for them again. (Before the keys had it, kept ones drew at the
            // wrong size: on the MacBook (1.0) the renderer came up at the 2x
            // fallback before the compositor's scale arrived and the bar's
            // icon glyphs stayed at 2x — Max, 2026-09-30: "the macbook options
            // are oversized".)
            self.label_cache.clear();
        self.label_fit.clear();
            self.volatile.clear();
            self.damage_prev = None;
        }
    }

    pub fn needs_frame_throttle(&self) -> bool {
        self.frame_throttle
    }

    /// Whether the GPU has finished the last frame, so a new one can start
    /// without queueing behind it. Always true on a software adapter. Never
    /// blocks: a non-blocking poll delivers the completion, if it happened.
    pub fn gpu_ready(&self) -> bool {
        if !self.pace_by_gpu {
            return true;
        }
        let _ = self.device.poll(wgpu::Maintain::Poll);
        !self.gpu_busy.load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn measure_text(&self, text: &str, font_px: f32, family: Option<&str>) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let _perf = crate::perf::MEASURE.time();
        // Measured once per (text, size, family): the dock measured the word
        // "Search" on every frame it drew — a fresh buffer, shaped, ~150 µs
        // on the Acer, 8 % of a launcher frame (2026-10-04). The answer only
        // depends on the fonts, which are the same for every renderer.
        MEASURED.with(|cache| {
            let mut cache = cache.borrow_mut();
            let (map, key) = &mut *cache;
            key.clear();
            use std::fmt::Write as _;
            let _ = write!(
                key,
                "{}\u{1}{}\u{1}{text}",
                font_px.to_bits(),
                family.unwrap_or("")
            );
            if let Some(&w) = map.get(key.as_str()) {
                return w;
            }
            let _shape = crate::perf::SHAPE.time();
            let mut font_system = self.font_system.borrow_mut();
            let mut buffer =
                TextBuffer::new(&mut font_system, Metrics::new(font_px, font_px * 1.3));
            let (fam, weight) = resolve_family(family);
            set_words(&mut buffer, &mut font_system, text, Attrs::new().family(fam).weight(weight));
            buffer.shape_until_scroll(&mut font_system, false);
            let w = buffer
                .layout_runs()
                .map(|run| run.line_w)
                .fold(0.0, f32::max);
            // Live text (a query, a clock) makes new keys for ever: start
            // over rather than grow.
            if map.len() >= MEASURED_CAP {
                map.clear();
            }
            map.insert(key.clone(), w);
            w
        })
    }

    /// Draw one line of `text` OFF the screen: `put(x, y, [r, g, b, a])` is
    /// called for every pixel the glyphs cover (straight alpha; `x`, `y`
    /// from the line's top-left corner), in the renderer's own fonts. For
    /// a picture made on the CPU — a drag image (`card/view.rs`).
    pub fn text_to_pixels(
        &mut self,
        text: &str,
        font_px: f32,
        family: Option<&str>,
        color: [u8; 4],
        put: &mut dyn FnMut(i32, i32, [u8; 4]),
    ) {
        if text.is_empty() {
            return;
        }
        let mut font_system = self.font_system.borrow_mut();
        let mut swash = self.swash.borrow_mut();
        let mut buffer = TextBuffer::new(&mut font_system, Metrics::new(font_px, font_px * 1.3));
        let (fam, weight) = resolve_family(family);
        set_words(&mut buffer, &mut font_system, text, Attrs::new().family(fam).weight(weight));
        buffer.shape_until_scroll(&mut font_system, false);
        buffer.draw(
            &mut font_system,
            &mut swash,
            glyphon::Color::rgba(color[0], color[1], color[2], color[3]),
            |x, y, w, h, c| {
                for dy in 0..h as i32 {
                    for dx in 0..w as i32 {
                        put(x + dx, y + dy, [c.r(), c.g(), c.b(), c.a()]);
                    }
                }
            },
        );
    }

    /// Overwrite one icon texture-array layer (a dynamic package icon in
    /// the reserved tail of the array). Out-of-range layers and missing
    /// textures are ignored — a rescan re-uploads shortly anyway.
    pub fn update_icon_layer(&mut self, layer: u32, pixels: &[u8]) {
        if self.icon_texture.is_none() {
            return;
        }
        // A whole chain, or the tail of one from some level on (a menu
        // symbol's, `apps::symbol_chain`): the length says which.
        let Some(from) = (0..ICON_MIPS).find(|f| pixels.len() == crate::apps::icon_chain_bytes(ICON_SIZE >> f)) else {
            return;
        };
        if layer >= self.icon_layer_cap {
            return;
        }
        if layer >= self.icon_layer_count {
            self.grow_icon_array(layer + 1);
        }
        // (A chain of the set still waiting for this layer would overwrite
        // the picture written now.)
        self.icon_backlog.retain(|(l, _)| *l != layer);
        let Some(texture) = &self.icon_texture else {
            return;
        };
        write_icon_chain_from(&self.queue, texture, layer, pixels, from);
        // The layer shows something else: its draws must damage.
        let at = layer as usize;
        if self.icon_layer_gen.len() <= at {
            self.icon_layer_gen.resize(at + 1, 0);
        }
        self.icon_layer_gen[at] = self.icon_layer_gen[at].wrapping_add(1);
    }
    /// Hold the glass's own light still (its iridescent edges, the shader's
    /// `time`) for the frames drawn while `held`: frames that are there for
    /// something else only (the control panel's pills' orbit) then change
    /// nothing of the glass — with a setting open, nothing at all, and the
    /// frame is not presented. Each one used to repaint the card's four edge
    /// bands (13.7 % of the dock), and on a VRR screen that damage kept the
    /// panel at its full rate (Hyprland 15 % with the panel open). The light
    /// stands still as it does whenever no frames are drawn (the apps box
    /// open), and goes on from there.
    pub fn hold_lights(&mut self, held: bool) {
        self.lights_held = held;
    }

    /// The part of Golem this surface draws (Controls → Rounded corners):
    /// a part made square draws every corner here square.
    pub fn set_part(&mut self, part: crate::corners::Part) {
        self.part = Some(part);
    }

    /// Render one frame of the given scene.
    ///
    /// `cursor` is the pointer position in surface pixels, used for the
    /// glass cursor-spotlight effect; `None` when the pointer is outside
    /// the surface.
    // One knob per surface-level concern; a struct for them would be read at
    // every call site for what is a line each here.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        scene: &Scene,
        text_color: [f32; 4],
        cursor: Option<(f32, f32)>,
        squircle: f32,
        thumb_base: u32,
        mut visible: Option<&mut crate::visible::SurfaceVisible>,
        before_present: &mut dyn FnMut(),
    ) -> anyhow::Result<Frame> {
        let _perf = crate::perf::RENDER.time();
        crate::perf::mark("render");
        // `w`/`h` are the physical framebuffer size; the scene is authored in
        // logical px. Geometry pipelines map `px / screen → NDC`, so feeding a
        // *logical* `screen` while the framebuffer is physical scales all
        // geometry up to physical resolution for free — no shader changes.
        // Text (glyphon) is the exception: it must be shaped at physical px to
        // stay crisp, so its metrics, positions and clip bounds are scaled by
        // `scale` below.
        let (w, h) = (self.config.width, self.config.height);
        let scale = self.scale;
        let (lw, lh) = (w as f32 / scale, h as f32 / scale);

        // Advance anim_time only while frames are rendered — no phase jump
        // when the dock hides (no frames) and then reappears.
        let now = std::time::Instant::now();
        let dt = self
            .last_render
            .map(|l| now.duration_since(l).as_secs_f32().min(0.1))
            .unwrap_or(0.0);
        self.last_render = Some(now);
        if !self.lights_held {
            self.anim_time += dt;
        }

        let cursor_px = cursor.map(|(x, y)| [x, y]).unwrap_or([-9999.0, -9999.0]);

        // Instance buffers: unclipped ranges first, then one scissored
        // range per section grid.
        // The first rect is always the card background (per Scene layout);
        // give it the glass material flag so the shader applies all 9 layers.
        // ROUNDED CORNERS (`corners.rs`): this surface's part, or a grid's own.
        let round = self.part.map_or(1.0, crate::corners::k);
        let plates_square = 1.0 - crate::corners::k(crate::corners::Part::Icons);
        let box_rect = scene.box_rect.map(|(r, radius)| (r, radius * round));
        let mut shadows: Vec<ShadowInstance> = scene.shadows.iter().map(|s| shadow_instance(s, round)).collect();
        let n_shadows = shadows.len() as u32;
        // Overlay shadows (neumorphic button depth) ride the same buffer but are
        // drawn after the unclipped fills, not behind them.
        shadows.extend(scene.overlay_shadows.iter().map(|s| shadow_instance(s, round)));
        let n_overlay_shadows = shadows.len() as u32 - n_shadows;
        let mut rects: Vec<RectInstance> = scene.rects.iter().map(|r| rect_instance(r, round)).collect();
        let n_rects_unclipped = rects.len() as u32;
        let mut icons: Vec<IconInstance> = scene
            .icons
            .iter()
            .enumerate()
            .map(|(n, i)| IconInstance {
                rot: scene.icon_rot.get(n).copied().unwrap_or(0.0),
                fade: scene.icon_fade.get(n).copied().unwrap_or(1.0),
                ..clip_corner(icon_instance(i), round)
            })
            .collect();
        let n_icons_unclipped = icons.len() as u32;
        // Per grid: (clip, rect range, icon range) into the shared buffers.
        let grid_ranges: Vec<(
            crate::content::Rect,
            std::ops::Range<u32>,
            std::ops::Range<u32>,
        )> = scene
            .grids
            .iter()
            .map(|grid| {
                let r0 = rects.len() as u32;
                let k = grid.part.map_or(round, crate::corners::k);
                rects.extend(grid.rects.iter().map(|r| rect_instance(r, k)));
                let i0 = icons.len() as u32;
                icons.extend(grid.icons.iter().map(|i| IconInstance { fade: grid.fade.unwrap_or(1.0), ..clip_corner(icon_instance(i), k) }));
                (grid.clip, r0..rects.len() as u32, i0..icons.len() as u32)
            })
            .collect();
        // Overlay icons (drag ghost) ride the same buffer, drawn last.
        let o0 = icons.len() as u32;
        icons.extend(scene.overlay.iter().map(|i| clip_corner(icon_instance(i), round)));
        let overlay_range = o0..icons.len() as u32;
        // The moving picture rides the same buffer, drawn after its grid.
        let video_at: Option<(usize, u32)> = scene.video.as_ref().filter(|_| self.video_bind.is_some()).map(|(after, v)| {
            icons.push(clip_corner(icon_instance(v), round));
            (*after, icons.len() as u32 - 1)
        });

        // Shape the visible labels and hand them to glyphon.
        let alpha = scene.alpha.clamp(0.0, 1.0);
        let words = |c: [f32; 4]| -> [f32; 4] {
            if self.labels_linear {
                [crate::options::linear_to_srgb(c[0]), crate::options::linear_to_srgb(c[1]), crate::options::linear_to_srgb(c[2]), c[3]]
            } else {
                c
            }
        };
        let text_color = words(text_color);
        let text_rgba = glyphon::Color::rgba(
            (text_color[0] * 255.0) as u8,
            (text_color[1] * 255.0) as u8,
            (text_color[2] * 255.0) as u8,
            (text_color[3] * alpha * 255.0) as u8,
        );
        // Collect every label with its default clip: grid labels clip to
        // the grid viewport, top-level labels to their own clip rect.
        let full = crate::content::Rect {
            x: 0.0,
            y: 0.0,
            w: lw,
            h: lh,
        };
        let mut all_labels: Vec<(&crate::content::Label, crate::content::Rect)> = Vec::new();
        for label in &scene.labels {
            all_labels.push((label, label.clip.unwrap_or(full)));
        }
        for grid in &scene.grids {
            for label in &grid.labels {
                all_labels.push((label, label.clip.unwrap_or(grid.clip)));
            }
        }

        // Shaping is by far the most expensive step of a frame, so
        // cacheable labels (stable text like app names) keep their
        // shaped buffers across frames; volatile ones (the live query)
        // are shaped fresh into `fresh` each frame.
        // Shaped at physical px (metrics × scale) so glyphs are rasterized at
        // the resolution they are displayed, then laid out in physical coords.
        let shape = |font_system: &mut FontSystem, label: &crate::content::Label| {
            let _shape = crate::perf::SHAPE.time();
            let mut buffer = TextBuffer::new(
                font_system,
                Metrics::new(label.font_px * scale, label.line_px * scale),
            );
            // A hair of slack on the width. A box that hugs its text is sized
            // from `measure_text` in logical px and laid out here in physical
            // px: the same shaping, scaled twice through f32, lands an ulp on
            // either side of the box — and when the text comes out the wider
            // by that ulp, cosmic-text wraps its last glyph onto a second line
            // the box never shows. The ASUS at scale 0.67 read "Searc" under
            // its dock box (2026-10-15); the dev box at 1.25 happened to round
            // the other way. Half a pixel can never show as overflow and ends
            // the coin toss for every label at once.
            buffer.set_size(
                font_system,
                Some(label.max_w * scale + WIDTH_SLACK),
                Some(label.line_px * scale),
            );
            let (family, weight) = resolve_family(label.family);
            set_words(&mut buffer, font_system, &label.text, Attrs::new().family(family).weight(weight));
            buffer.shape_until_scroll(font_system, false);
            buffer
        };
        self.frame_no += 1;
        let frame_no = self.frame_no;
        // Volatile labels nobody drew for a while are forgotten.
        if self.volatile.len() > 512 {
            self.volatile.retain(|_, v| v.used + 1 >= frame_no);
        } else {
            self.volatile
                .retain(|_, v| v.used + VOLATILE_KEEP >= frame_no);
        }
        // Where each label's shaped buffer lives: (volatile?, key).
        let mut shaped: Vec<(bool, String)> = Vec::with_capacity(all_labels.len());
        let font_system = self.font_system.clone();
        let mut font_system = font_system.borrow_mut();
        let swash = self.swash.clone();
        let mut swash = swash.borrow_mut();
        for (label, _) in &all_labels {
            if label.cache {
                let key = label_key(label, scale);
                let want_w = label.max_w * scale;
                let right = self.label_cache.contains_key(&key)
                    && self.label_fit.get(&key).is_some_and(|&(w, fits, line_w)| {
                        w == want_w || (fits && want_w >= line_w)
                    });
                if !right {
                    let buffer = shape(&mut font_system, label);
                    let laid_out: usize = buffer
                        .lines
                        .iter()
                        .map(|l| l.layout_opt().as_ref().map_or(0, Vec::len))
                        .sum();
                    let line_w = buffer.layout_runs().map(|run| run.line_w).fold(0.0, f32::max);
                    // (A text of several lines fits when it wrapped nowhere.)
                    let lines = label.text.lines().count().max(1);
                    self.label_fit.insert(key.clone(), (want_w, laid_out <= lines, line_w));
                    self.label_cache.insert(key.clone(), buffer);
                }
                shaped.push((false, key));
            } else {
                let key = volatile_key(label, scale);
                let want_w = label.max_w * scale;
                match self.volatile.get_mut(&key) {
                    Some(v) if v.max_w == want_w || (v.fits && want_w >= v.line_w) => {
                        v.used = frame_no;
                    }
                    _ => {
                        let buffer = shape(&mut font_system, label);
                        let laid_out: usize = buffer
                            .lines
                            .iter()
                            .map(|l| l.layout_opt().as_ref().map_or(0, Vec::len))
                            .sum();
                        let line_w = buffer.layout_runs().next().map_or(0.0, |run| run.line_w);
                        self.volatile.insert(
                            key.clone(),
                            VolatileLabel {
                                buffer,
                                max_w: want_w,
                                fits: laid_out <= 1,
                                line_w,
                                used: frame_no,
                            },
                        );
                    }
                }
                shaped.push((true, key));
            }
        }

        let dim_rgba = glyphon::Color::rgba(
            (text_color[0] * 255.0) as u8,
            (text_color[1] * 255.0) as u8,
            (text_color[2] * 255.0) as u8,
            // THE STANDARD (D5): `ink-secondary` — every dimmed label is
            // supporting text that is read (a song's detail, the phone's
            // notes, the playing time).
            (text_color[3] * alpha * crate::tokens::ink_secondary() * 255.0) as u8,
        );
        let mut text_buffers: Vec<(&TextBuffer, (f32, f32), TextBounds, glyphon::Color)> =
            Vec::new();
        // Where each label's ink can fall and what it shows, for the damage.
        let track_damage = self.track_damage;
        let mut label_marks: Vec<([f32; 4], u64)> = Vec::new();
        for (i, (label, clip)) in all_labels.iter().enumerate() {
            let (volatile, key) = &shaped[i];
            let buffer = if *volatile {
                match self.volatile.get(key) {
                    Some(v) => &v.buffer,
                    None => continue,
                }
            } else {
                match self.label_cache.get(key) {
                    Some(buffer) => buffer,
                    None => continue,
                }
            };
            // Measure the shaped line; center about the anchor when
            // requested; snap to whole pixels so glyphs stay crisp.
            // Everything here is physical px: the buffer was shaped at
            // metrics × scale, so `line_w` and the anchor/clip must scale too.
            let line_w = buffer
                .layout_runs()
                .next()
                .map(|run| run.line_w)
                .unwrap_or(0.0)
                .min(label.max_w * scale);
            let left = if label.centered {
                (label.pos.0 * scale - line_w / 2.0).round()
            } else {
                (label.pos.0 * scale).round()
            };
            let top = (label.pos.1 * scale).round();
            let bounds = TextBounds {
                left: (clip.x * scale) as i32,
                top: (clip.y * scale) as i32,
                right: ((clip.x + clip.w) * scale) as i32,
                bottom: ((clip.y + clip.h) * scale).min(h as f32) as i32,
            };
            let col = match label.color.map(words) {
                Some(c) => glyphon::Color::rgba(
                    (c[0] * 255.0) as u8,
                    (c[1] * 255.0) as u8,
                    (c[2] * 255.0) as u8,
                    (c[3] * alpha * 255.0) as u8,
                ),
                None if label.dim => dim_rgba,
                None => text_rgba,
            };
            if track_damage {
                // Every glyph's ink lies around its origin on the baseline:
                // a font size to each side and below, one and a half above
                // (overhangs, accents, an emoji's bitmap) — and never outside
                // the label's clip. Stacked marks carry their own offsets.
                let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                for run in buffer.layout_runs() {
                    for g in run.glyphs {
                        let f = g.font_size;
                        let ox = left + g.x + f * g.x_offset;
                        let oy = top + run.line_y + g.y - f * g.y_offset;
                        x0 = x0.min(ox - f);
                        x1 = x1.max(ox + g.w + f);
                        y0 = y0.min(oy - 1.5 * f);
                        y1 = y1.max(oy + f);
                    }
                }
                if x1 > x0 {
                    use crate::damage::hash_bytes;
                    let mut hash = hash_bytes(KIND_LABEL, label.text.as_bytes());
                    hash = hash_bytes(hash, label.family.unwrap_or("").as_bytes());
                    hash = hash_bytes(
                        hash,
                        bytemuck::bytes_of(&[
                            label.font_px * scale,
                            label.line_px * scale,
                            label.max_w * scale,
                            left,
                            top,
                        ]),
                    );
                    hash = hash_bytes(
                        hash,
                        bytemuck::bytes_of(&[
                            bounds.left,
                            bounds.top,
                            bounds.right,
                            bounds.bottom,
                            col.0 as i32,
                        ]),
                    );
                    label_marks.push((
                        [
                            x0.max(bounds.left as f32),
                            y0.max(bounds.top as f32),
                            x1.min(bounds.right as f32),
                            y1.min(bounds.bottom as f32),
                        ],
                        hash,
                    ));
                }
            }
            text_buffers.push((buffer, (left, top), bounds, col));
        }

        // Grids before `split` are the base scene (offscreen, blurred behind
        // the box); from `split` on is the box overlay (composited on top).
        let split = scene
            .blur_split
            .unwrap_or(grid_ranges.len())
            .min(grid_ranges.len());

        // The wallpapers' tiles are graded here, at the slider's level now.
        let wall_uniform = crate::wall_tint::Grade::of(&crate::palette::wall_shown()).uniform();
        // What this frame shows, tile by tile, in draw order — and from it
        // what changed since the frame before (see `crate::damage`).
        // `None`: everything.
        let mut damage: Option<Vec<crate::damage::Rect>> = None;
        let mut frame_tiles: Option<crate::damage::TileMap> = None;
        if track_damage {
            use crate::damage::{hash_bytes, mix};
            let mut tiles = std::mem::take(&mut self.damage_cur);
            tiles.reset(w, h);
            let fade = u64::from(alpha.to_bits());
            let wall_hash = hash_bytes(fade, bytemuck::bytes_of(&wall_uniform));
            let deps = FrameDeps {
                fade,
                lights: hash_bytes(
                    fade,
                    bytemuck::bytes_of(&[self.anim_time, cursor_px[0], cursor_px[1]]),
                ),
                neck: scene
                    .neck
                    .filter(|n| n[0] > -9000.0)
                    .map(|n| hash_bytes(fade, bytemuck::bytes_of(&n))),
                icons: mix(
                    mix(
                        mix(
                            hash_bytes(fade, bytemuck::bytes_of(&[squircle, thumb_base as f32, plates_square])),
                            hash_bytes(fade, bytemuck::bytes_of(&crate::palette::icon_filter())),
                        ),
                        wall_hash,
                    ),
                    self.icon_epoch,
                ),
            };
            let gens = &self.icon_layer_gen;
            let grid = |tiles: &mut crate::damage::TileMap,
                        (clip, rect_range, icon_range): &(
                crate::content::Rect,
                std::ops::Range<u32>,
                std::ops::Range<u32>,
            )| {
                let Some(clip) = scissor_of(clip, scale, w, h) else {
                    return;
                };
                for r in &rects[rect_range.start as usize..rect_range.end as usize] {
                    mark_rect(tiles, r, Some(clip), scale, &deps);
                }
                for i in &icons[icon_range.start as usize..icon_range.end as usize] {
                    mark_icon(tiles, i, Some(clip), scale, &deps, gens);
                }
            };
            for s in &shadows[..n_shadows as usize] {
                mark_shadow(&mut tiles, s, scale);
            }
            for r in &rects[..n_rects_unclipped as usize] {
                mark_rect(&mut tiles, r, None, scale, &deps);
            }
            for s in &shadows[n_shadows as usize..] {
                mark_shadow(&mut tiles, s, scale);
            }
            if self.icon_bind.is_some() {
                for i in &icons[..n_icons_unclipped as usize] {
                    mark_icon(&mut tiles, i, None, scale, &deps, gens);
                }
            }
            for g in &grid_ranges[..split] {
                grid(&mut tiles, g);
            }
            // The frosted box shows a blur of everything under it: it
            // depends on the whole base scene.
            if let Some((r, radius)) = box_rect {
                let base = tiles.digest();
                tiles.mark(
                    [
                        r.x * scale,
                        r.y * scale,
                        (r.x + r.w) * scale,
                        (r.y + r.h) * scale,
                    ],
                    mix(
                        hash_bytes(
                            KIND_BACKDROP,
                            bytemuck::bytes_of(&[r.x, r.y, r.w, r.h, radius]),
                        ),
                        base,
                    ),
                );
            }
            for g in &grid_ranges[split..] {
                grid(&mut tiles, g);
            }
            for (b, hash) in &label_marks {
                tiles.mark(*b, *hash);
            }
            for i in &icons[overlay_range.start as usize..overlay_range.end as usize] {
                mark_icon(&mut tiles, i, None, scale, &deps, gens);
            }
            // The moving picture is drawn whole at every frame: its texture
            // is written behind the damage's back (a paused one kept only
            // the swapchain's older buffer where it was not redrawn).
            if let Some((_, at)) = video_at {
                let i = &icons[at as usize];
                let b = [i.rect_min[0] * scale, i.rect_min[1] * scale, i.rect_max[0] * scale, i.rect_max[1] * scale];
                tiles.mark(b, mix(hash_bytes(KIND_ICON, bytemuck::bytes_of(i)), mix(self.video_gen, frame_no)));
            }
            damage = match &self.damage_prev {
                Some(prev) if prev.same_size(&tiles) => Some(tiles.changed(prev)),
                _ => None,
            };
            frame_tiles = Some(tiles);
        }

        // It shows exactly what the last presented frame does: nothing to
        // draw, nothing to present. (The damage check draws it anyway: an
        // unchanged frame must come out pixel for pixel the same.)
        if matches!(&damage, Some(d) if d.is_empty()) && self.damage_check.is_none() {
            crate::perf::DAMAGE_FRAMES.hit();
            crate::perf::DAMAGE_NONE.hit();
            crate::perf::SURFACE_PX.add(u64::from(w) * u64::from(h));
            if let Some(tiles) = frame_tiles {
                self.damage_cur = tiles;
            }
            return Ok(Frame::Unchanged);
        }

        // A capture's frame goes into its own texture: no swapchain image.
        let cap = self.capture.take();
        // A lost surface is not asked again (each ask was a 1 s timeout):
        // nothing goes on it until it is made again.
        if self.lost && cap.is_none() {
            return Err(SurfaceLost.into());
        }
        let frame = if cap.is_some() {
            None
        } else {
            let acquire = crate::perf::RENDER_ACQUIRE.time();
            crate::perf::mark("acquire");
            let frame = match self.surface.get_current_texture() {
                Ok(frame) => frame,
                // Timeout is recovered the same way as Lost/Outdated: a fresh
                // swapchain. On AMD (RADV) under Hyprland's explicit sync, the
                // compositor can drop our buffers without signalling their release
                // (seen when a system switch finished, thinkpad 2026-09-29). The
                // first acquire then times out, and every later acquire on that
                // swapchain spins inside Mesa's release wait forever: the main
                // loop is wedged at ~70% of a core, IPC stops answering, install
                // tiles freeze on "Installing…". Reconfiguring drops the stranded
                // images, so the next acquire gets a new one.
                //
                // `Other` is what an acquire answers once an error was logged
                // instead of fatal (`gpu_error`), such as a reconfigure that
                // failed: the surface is left unconfigured, and only configuring
                // it again brings it back.
                Err(
                    e @ (wgpu::SurfaceError::Lost
                    | wgpu::SurfaceError::Outdated
                    | wgpu::SurfaceError::Timeout
                    | wgpu::SurfaceError::Other),
                ) => {
                    if matches!(e, wgpu::SurfaceError::Timeout | wgpu::SurfaceError::Other) {
                        tracing::warn!("swapchain acquire: {e}; recreating it");
                    }
                    self.surface.configure(&self.device, &self.config);
                    // A new swapchain: its first image is new as a whole.
                    self.damage_prev = None;
                    damage = None;
                    match self.surface.get_current_texture() {
                        Ok(frame) => frame,
                        Err(e) => {
                            // (See `SurfaceLost`.)
                            tracing::warn!("swapchain unrecoverable after reconfigure ({e}): the surface is lost");
                            self.lost = true;
                            return Err(SurfaceLost.into());
                        }
                    }
                }
                Err(e) => return Err(anyhow!("get_current_texture: {e}")),
            };
            drop(acquire);
            Some(frame)
        };
        let surface_view = frame
            .as_ref()
            .map(|f| f.texture.create_view(&wgpu::TextureViewDescriptor::default()));
        let view: &wgpu::TextureView = match (&cap, &surface_view) {
            (Some(c), _) => &c.view,
            (None, Some(v)) => v,
            (None, None) => return Err(anyhow!("no target to draw into")),
        };

        self.queue.write_buffer(
            &self.globals_buf,
            0,
            bytemuck::bytes_of(&Globals {
                screen: [lw, lh],
                alpha: scene.alpha.clamp(0.0, 1.0),
                time: self.anim_time,
                cursor: cursor_px,
                squircle,
                thumb_base: thumb_base as f32,
                neck: scene.neck.unwrap_or([-9999.0, 0.0, 0.0, 0.0]),
                // (y: the icons' plates drawn square — Controls → Rounded corners.)
                light: [if crate::look::dark() { 1.0 } else { 0.0 }, plates_square, 0.0, 0.0],
                filt: crate::palette::icon_filter(),
                wall: wall_uniform,
            }),
        );

        let rect_buf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("waverunner.rects"),
                contents: bytemuck::cast_slice(&rects),
                usage: wgpu::BufferUsages::VERTEX,
            });
        // `create_buffer_init` rejects empty contents; only build the shadow
        // buffer when there is at least one band to draw.
        let shadow_buf = (!shadows.is_empty()).then(|| {
            self.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("waverunner.shadows"),
                    contents: bytemuck::cast_slice(&shadows),
                    usage: wgpu::BufferUsages::VERTEX,
                })
        });
        let icon_buf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("waverunner.icon-instances"),
                contents: bytemuck::cast_slice(&icons),
                usage: wgpu::BufferUsages::VERTEX,
            });
        // One-instance buffer for the box's frosted backdrop (only when a
        // box is open).
        let backdrop_buf = box_rect.map(|(r, radius)| {
            let inst = BoxBackdropInstance {
                rect_min: [r.x, r.y],
                rect_max: [r.x + r.w, r.y + r.h],
                radius,
                screen: [lw, lh],
                _pad: 0.0,
            };
            self.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("waverunner.box-backdrop"),
                    contents: bytemuck::bytes_of(&inst),
                    usage: wgpu::BufferUsages::VERTEX,
                })
        });

        self.text_viewport.update(
            &self.queue,
            Resolution {
                width: w,
                height: h,
            },
        );
        let areas = text_buffers
            .iter()
            .map(|(buffer, pos, bounds, col)| TextArea {
                buffer,
                left: pos.0,
                top: pos.1,
                scale: 1.0,
                bounds: *bounds,
                default_color: *col,
                custom_glyphs: &[],
            });
        crate::perf::mark("text");
        self.text_renderer
            .prepare(
                &self.device,
                &self.queue,
                &mut font_system,
                &mut self.text_atlas,
                &self.text_viewport,
                areas,
                &mut swash,
            )
            .context("glyphon prepare failed")?;

        // The damage check composes the frame into a texture it can read.
        if let Some(check) = &mut self.damage_check {
            let make = || {
                make_check_target(
                    &self.device,
                    self.config.format,
                    w,
                    h,
                    &self.blit_layout,
                    &self.blit_sampler,
                )
            };
            if !matches!(&check.target, Some(t) if t.width == w && t.height == h) {
                check.target = Some(make());
            }
            check.twin = check.paths && backdrop_buf.is_none();
            if check.twin
                && !matches!(&check.two_step, Some((t, ..)) if t.width == w && t.height == h)
            {
                let (_, scene_view, scene_bind) = make_scene_target(
                    &self.device,
                    self.config.format,
                    w,
                    h,
                    &self.blit_layout,
                    &self.blit_sampler,
                );
                check.two_step = Some((make(), scene_view, scene_bind));
            }
        }
        let check_target = self.damage_check.as_ref().and_then(|c| c.target.as_ref());
        let two_step = self
            .damage_check
            .as_ref()
            .filter(|c| c.twin)
            .and_then(|c| c.two_step.as_ref());

        // A frame with a frosted box is drawn in two steps (the base scene
        // offscreen, so the box can sample a blurred copy of it); every other
        // frame goes straight into its target.
        if backdrop_buf.is_none() {
            self.frost = None;
        } else if self.frost.is_none() {
            let make = || {
                make_scene_target(
                    &self.device,
                    self.config.format,
                    w,
                    h,
                    &self.blit_layout,
                    &self.blit_sampler,
                )
            };
            let (_, scene_view, scene_bind) = make();
            let (_, a_view, a_bind) = make();
            let (_, b_view, b_bind) = make();
            self.frost = Some(FrostTargets {
                scene_view,
                scene_bind,
                a_view,
                a_bind,
                b_view,
                b_bind,
            });
        }
        let target = check_target.map_or(view, |t| &t.view);

        // Scissored grid draws: rects, then icons, per grid (`first` is the
        // index of the first of `grids` in the scene: the moving picture
        // goes after its own).
        let draw_grids = |pass: &mut wgpu::RenderPass<'_>,
                          first: usize,
                          grids: &[(
            crate::content::Rect,
            std::ops::Range<u32>,
            std::ops::Range<u32>,
        )]| {
            for (n, (clip, rect_range, icon_range)) in grids.iter().enumerate() {
                let Some([sx, sy, sw, sh]) = scissor_of(clip, scale, w, h) else {
                    continue;
                };
                pass.set_scissor_rect(sx, sy, sw, sh);
                if !rect_range.is_empty() {
                    pass.set_pipeline(&self.rect_pipeline);
                    pass.set_vertex_buffer(0, rect_buf.slice(..));
                    pass.draw(0..4, rect_range.clone());
                }
                if !icon_range.is_empty() {
                    if let Some(icon_bind) = &self.icon_bind {
                        pass.set_pipeline(&self.icon_pipeline);
                        pass.set_bind_group(1, icon_bind, &[]);
                        pass.set_vertex_buffer(0, icon_buf.slice(..));
                        pass.draw(0..4, icon_range.clone());
                    }
                }
                if let (Some((after, at)), Some(video_bind)) = (video_at, &self.video_bind) {
                    if after == first + n {
                        pass.set_pipeline(&self.icon_pipeline);
                        pass.set_bind_group(1, video_bind, &[]);
                        pass.set_vertex_buffer(0, icon_buf.slice(..));
                        pass.draw(0..4, at..at + 1);
                    }
                }
            }
            pass.set_scissor_rect(0, 0, w, h);
        };
        // The base scene: everything a box would frost.
        let draw_base = |pass: &mut wgpu::RenderPass<'_>| {
            pass.set_bind_group(0, &self.globals_bind, &[]);

            // Behind everything: the dock's soft top-edge shadow.
            if let Some(shadow_buf) = &shadow_buf {
                pass.set_pipeline(&self.shadow_pipeline);
                pass.set_vertex_buffer(0, shadow_buf.slice(..));
                pass.draw(0..4, 0..n_shadows);
            }

            // Unclipped: card background + dock hover, then dock icons.
            if n_rects_unclipped > 0 {
                pass.set_pipeline(&self.rect_pipeline);
                pass.set_vertex_buffer(0, rect_buf.slice(..));
                pass.draw(0..4, 0..n_rects_unclipped);
            }
            // Over the fills: neumorphic button shadows.
            if n_overlay_shadows > 0 {
                if let Some(shadow_buf) = &shadow_buf {
                    pass.set_pipeline(&self.shadow_pipeline);
                    pass.set_vertex_buffer(0, shadow_buf.slice(..));
                    pass.draw(0..4, n_shadows..(n_shadows + n_overlay_shadows));
                }
            }
            if n_icons_unclipped > 0 {
                if let Some(icon_bind) = &self.icon_bind {
                    pass.set_pipeline(&self.icon_pipeline);
                    pass.set_bind_group(1, icon_bind, &[]);
                    pass.set_vertex_buffer(0, icon_buf.slice(..));
                    pass.draw(0..4, 0..n_icons_unclipped);
                }
            }

            // Base section grids (everything before the box overlay), each
            // under its own scissor rect.
            draw_grids(pass, 0, &grid_ranges[..split]);
        };
        // What goes over it: the box's panel and members (the grids from
        // `split` on), all text, the drag ghost.
        let draw_overlay = |pass: &mut wgpu::RenderPass<'_>| -> anyhow::Result<()> {
            pass.set_bind_group(0, &self.globals_bind, &[]);
            draw_grids(pass, split, &grid_ranges[split..]);

            // Text renders unscissored: every TextArea carries its own clip
            // bounds, so labels outside the grid still show.
            if !text_buffers.is_empty() {
                self.text_renderer
                    .render(&self.text_atlas, &self.text_viewport, pass)
                    .context("glyphon render failed")?;
            }

            // Topmost: the drag ghost. Glyphon replaced bind group 0 with
            // its atlas; restore our globals before touching our pipelines.
            if !overlay_range.is_empty() {
                pass.set_bind_group(0, &self.globals_bind, &[]);
                if let Some(icon_bind) = &self.icon_bind {
                    pass.set_pipeline(&self.icon_pipeline);
                    pass.set_bind_group(1, icon_bind, &[]);
                    pass.set_vertex_buffer(0, icon_buf.slice(..));
                    pass.draw(0..4, overlay_range.clone());
                }
            }
            Ok(())
        };

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("waverunner.frame"),
            });
        match (&self.frost, &backdrop_buf) {
            (Some(frost), Some(backdrop_buf)) => {
                // Pass 1: the base scene into the offscreen texture.
                draw_base(&mut clear_pass(
                    &mut encoder,
                    &frost.scene_view,
                    "waverunner.scene",
                ));

                // Blur passes: scene → a (horizontal) → b (vertical).
                // Separable Gaussian for a smooth frost.
                for (target_view, pipeline, src_bind, label) in [
                    (
                        &frost.a_view,
                        &self.blur_pipeline_h,
                        &frost.scene_bind,
                        "waverunner.blur-h",
                    ),
                    (
                        &frost.b_view,
                        &self.blur_pipeline_v,
                        &frost.a_bind,
                        "waverunner.blur-v",
                    ),
                ] {
                    let mut pass = clear_pass(&mut encoder, target_view, label);
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, src_bind, &[]);
                    pass.draw(0..3, 0..1);
                }

                // Pass 2: the base scene onto the target, the frosted box over
                // it, then the overlay.
                let mut pass = clear_pass(&mut encoder, target, "waverunner.composite");
                pass.set_pipeline(&self.blit_pipeline);
                pass.set_bind_group(0, &frost.scene_bind, &[]);
                pass.draw(0..3, 0..1);

                // Frosted backdrop: erase the box region, then fill it with the
                // blurred (b) scene — together a mix(base, blurred), so the box
                // keeps the base's translucency instead of going opaque.
                pass.set_vertex_buffer(0, backdrop_buf.slice(..));
                pass.set_bind_group(0, &frost.b_bind, &[]);
                pass.set_pipeline(&self.box_erase_pipeline);
                pass.draw(0..4, 0..1);
                pass.set_pipeline(&self.box_backdrop_pipeline);
                pass.draw(0..4, 0..1);

                draw_overlay(&mut pass)?;
            }
            _ => {
                // No box: one pass, straight into the target.
                let mut pass = clear_pass(&mut encoder, target, "waverunner.frame");
                draw_base(&mut pass);
                draw_overlay(&mut pass)?;
            }
        }
        // The damage check's copies are taken BEFORE anything samples the
        // texture they come from: on the GL backend (Mesa, the Broadwell
        // laptop) a texture read back after a pass had sampled it came out
        // with a few stale pixels around the last thing drawn — in the copy
        // only, the screen was right.
        let read_back = |encoder: &mut wgpu::CommandEncoder, t: &CheckTarget| {
            encoder.copy_texture_to_buffer(
                t.tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &t.buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(t.stride),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        };
        if let Some(t) = check_target {
            read_back(&mut encoder, t);
        }
        if let Some(c) = &cap {
            read_back(&mut encoder, c);
        }
        if let Some((twin, scene_view, scene_bind)) = two_step {
            // The same frame, the two-step way, to be compared.
            draw_base(&mut clear_pass(
                &mut encoder,
                scene_view,
                "waverunner.check-scene",
            ));
            {
                let mut pass = clear_pass(&mut encoder, &twin.view, "waverunner.check-composite");
                pass.set_pipeline(&self.blit_pipeline);
                pass.set_bind_group(0, scene_bind, &[]);
                pass.draw(0..3, 0..1);
                draw_overlay(&mut pass)?;
            }
            read_back(&mut encoder, twin);
        }
        if let Some(t) = check_target {
            // The checked frame goes to the screen unchanged.
            let mut pass = clear_pass(&mut encoder, view, "waverunner.damage-check");
            pass.set_pipeline(&self.blit_pipeline);
            pass.set_bind_group(0, &t.bind, &[]);
            pass.draw(0..3, 0..1);
        }

        crate::perf::mark("submit");
        {
            let _submit = crate::perf::RENDER_SUBMIT.time();
            self.queue.submit(std::iter::once(encoder.finish()));
        }
        if self.pace_by_gpu {
            use std::sync::atomic::Ordering;
            self.gpu_busy.store(true, Ordering::Release);
            let busy = self.gpu_busy.clone();
            self.queue
                .on_submitted_work_done(move || busy.store(false, Ordering::Release));
        }
        if track_damage {
            let area = |r: &crate::damage::Rect| r[2] as u64 * r[3] as u64;
            let full = u64::from(w) * u64::from(h);
            crate::perf::DAMAGE_FRAMES.hit();
            crate::perf::SURFACE_PX.add(full);
            crate::perf::DAMAGE_PX.add(damage.as_ref().map_or(full, |d| d.iter().map(area).sum()));
            if matches!(&damage, Some(d) if d.is_empty()) {
                crate::perf::DAMAGE_NONE.hit();
            }
            crate::perf::DAMAGE_RECTS.add(damage.as_ref().map_or(1, |d| d.len() as u64));
        }
        // Where this frame has anything to show: the compositor draws the
        // surface, and blurs behind it, nowhere else (see `crate::visible`).
        // Set here, with nothing fallible left before the present: its commit
        // carries the region and the frame together.
        if let (Some(visible), Some(tiles)) = (visible.as_deref_mut(), &frame_tiles) {
            visible.set(&tiles.drawn());
        }
        if self.damage_check.is_some() {
            self.check_damage(
                w,
                h,
                damage.as_deref(),
                visible.as_deref().and_then(|v| v.sent()),
            );
        }
        if self.present_damage {
            match damage {
                Some(rects) => wgpu_hal::present_damage::set_next(rects),
                None => wgpu_hal::present_damage::clear(),
            }
        }
        // The caller's frame request goes here, in the commit the present
        // makes. A `wl_surface.frame` is double-buffered state: made before a
        // render that then changes nothing, it waited on the surface for a
        // bare commit — which a compositor that damages only what a commit
        // changed does not draw, and a layer is answered only when drawn. The
        // OPTIONS bar sat on such a request through whole animations and drew
        // at the 100 ms overdue fallback (dev box, 165 Hz, 2026-10-06).
        let Some(frame) = frame else {
            // A capture: drawn and copied out, nothing to present.
            self.capture = cap;
            self.text_atlas.trim();
            return Ok(Frame::Presented);
        };
        before_present();
        crate::perf::mark("present");
        {
            let _present = crate::perf::RENDER_PRESENT.time();
            frame.present();
        }
        crate::perf::mark("presented");
        LAST_PRESENT.with(|t| t.set(Some(now)));
        if let Some(tiles) = frame_tiles {
            if let Some(old) = self.damage_prev.replace(tiles) {
                self.damage_cur = old;
            }
        }
        self.text_atlas.trim();
        Ok(Frame::Presented)
    }

    /// A CAPTURE: `scene` drawn as this surface draws it — its shaders, its
    /// fonts, its colours — into a texture of its own, `w`×`h` physical px at
    /// `scale`, and read back, never presented (the lock screen's banner
    /// pill, `lock_pills.rs`: a locked session shows nothing of the shell's
    /// surfaces, so the lock gets a picture of them). Straight alpha, as a
    /// picture file has it. The surface's next frame is drawn whole.
    pub fn capture(
        &mut self,
        scene: &Scene,
        text_color: [f32; 4],
        w: u32,
        h: u32,
        scale: f32,
        squircle: f32,
    ) -> anyhow::Result<image::RgbaImage> {
        let (w, h) = (w.max(1), h.max(1));
        let saved = (self.config.width, self.config.height, self.scale, self.track_damage, self.present_damage);
        let check = self.damage_check.take();
        self.config.width = w;
        self.config.height = h;
        self.scale = scale;
        self.track_damage = false;
        self.present_damage = false;
        self.capture = Some(make_check_target(
            &self.device,
            self.config.format,
            w,
            h,
            &self.blit_layout,
            &self.blit_sampler,
        ));
        // The picture's labels are shaped in caches of its own, dropped after:
        // the surface's own are neither crowded with buffers of another scale
        // nor trimmed for a frame they are not in.
        let shaped = (
            std::mem::take(&mut self.label_cache),
            std::mem::take(&mut self.label_fit),
            std::mem::take(&mut self.volatile),
        );
        let drawn = self.render(scene, text_color, None, squircle, 0, None, &mut || {});
        (self.label_cache, self.label_fit, self.volatile) = shaped;
        (self.config.width, self.config.height, self.scale, self.track_damage, self.present_damage) = saved;
        self.damage_check = check;
        self.damage_prev = None;
        self.frost = None;
        let target = self.capture.take();
        drawn?;
        let t = target.ok_or_else(|| anyhow!("the capture's target went missing"))?;
        let slice = t.buf.slice(..);
        let mapped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let done = mapped.clone();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            done.store(r.is_ok(), std::sync::atomic::Ordering::Release);
        });
        let _ = self.device.poll(wgpu::Maintain::Wait);
        if !mapped.load(std::sync::atomic::Ordering::Acquire) {
            return Err(anyhow!("the capture could not be read back"));
        }
        let bgra = matches!(self.config.format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
        let mut img = image::RgbaImage::new(w, h);
        {
            let data = slice.get_mapped_range();
            let stride = t.stride as usize;
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let p = &data[y * stride + x * 4..y * stride + x * 4 + 4];
                    let (r, g, b, a) = if bgra { (p[2], p[1], p[0], p[3]) } else { (p[0], p[1], p[2], p[3]) };
                    // (Premultiplied as the compositor takes it; a picture
                    // file's colour is the colour itself.)
                    let un = |c: u8| if a == 0 { 0 } else { ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8 };
                    img.put_pixel(x as u32, y as u32, image::Rgba([un(r), un(g), un(b), a]));
                }
            }
        }
        t.buf.unmap();
        Ok(img)
    }

    /// `WAVERUNNER_DAMAGE_CHECK`: read the frame just submitted back and
    /// compare it with the one before; every pixel that differs must lie in
    /// `damage` (`None` = the whole surface), and every pixel that is not
    /// transparent in `visible` (`None` = no region was given).
    fn check_damage(
        &mut self,
        w: u32,
        h: u32,
        damage: Option<&[crate::damage::Rect]>,
        visible: Option<&[crate::damage::Rect]>,
    ) {
        let Some(check) = &mut self.damage_check else {
            return;
        };
        let Some(t) = &check.target else {
            return;
        };
        let slice = t.buf.slice(..);
        let mapped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let done = mapped.clone();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            done.store(r.is_ok(), std::sync::atomic::Ordering::Release);
        });
        let _ = self.device.poll(wgpu::Maintain::Wait);
        if !mapped.load(std::sync::atomic::Ordering::Acquire) {
            tracing::warn!("damage check: the frame could not be read back");
            return;
        }
        let row = w as usize * 4;
        let stride = t.stride as usize;
        {
            let data = slice.get_mapped_range();
            crate::perf::DAMAGE_CHECKED.hit();
            // The two-step twin of a frame drawn straight into its target.
            if let Some((twin, ..)) = check.two_step.as_ref().filter(|_| check.twin) {
                let twin_slice = twin.buf.slice(..);
                let ok = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let done = ok.clone();
                twin_slice.map_async(wgpu::MapMode::Read, move |r| {
                    done.store(r.is_ok(), std::sync::atomic::Ordering::Release);
                });
                let _ = self.device.poll(wgpu::Maintain::Wait);
                if ok.load(std::sync::atomic::Ordering::Acquire) {
                    {
                        let other = twin_slice.get_mapped_range();
                        // How many pixels differ, by how much at most, and where.
                        let (mut differ, mut worst) = (0u64, 0u8);
                        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
                        for y in 0..h as usize {
                            let a = &data[y * stride..y * stride + row];
                            let b = &other[y * stride..y * stride + row];
                            if a == b {
                                continue;
                            }
                            for (x, (p, q)) in a.chunks_exact(4).zip(b.chunks_exact(4)).enumerate()
                            {
                                if p == q {
                                    continue;
                                }
                                differ += 1;
                                worst = p
                                    .iter()
                                    .zip(q)
                                    .map(|(c, d)| c.abs_diff(*d))
                                    .fold(worst, u8::max);
                                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                            }
                        }
                        crate::perf::PATHS_CHECKED.hit();
                        if differ > 0 {
                            crate::perf::PATHS_DIFFER.hit();
                            tracing::warn!(
                                "path check: frame {} ({w}x{h}): {differ} px differ between the one-pass and the two-step frame, by at most {worst}/255, within x {x0}..={x1} y {y0}..={y1}",
                                self.frame_no
                            );
                        }
                    }
                    twin.buf.unmap();
                }
            }
            if check.prev_size == (w, h) && check.prev.len() == row * h as usize {
                // Changed pixels outside the damage: how many, and their box.
                let (mut wrong, mut changed) = (0u64, 0u64);
                let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, -1, -1);
                for y in 0..h as usize {
                    let cur = &data[y * stride..y * stride + row];
                    let old = &check.prev[y * row..(y + 1) * row];
                    if cur == old {
                        continue;
                    }
                    for x in 0..w as usize {
                        if cur[x * 4..x * 4 + 4] == old[x * 4..x * 4 + 4] {
                            continue;
                        }
                        changed += 1;
                        let (px, py) = (x as i32, y as i32);
                        if damage.is_some_and(|d| !crate::damage::covers(d, px, py)) {
                            wrong += 1;
                            x0 = x0.min(px);
                            y0 = y0.min(py);
                            x1 = x1.max(px);
                            y1 = y1.max(py);
                        }
                    }
                }
                if wrong > 0 {
                    crate::perf::DAMAGE_MISSED.hit();
                    crate::perf::DAMAGE_MISSED_PX.add(wrong);
                    tracing::warn!(
                        "damage check: frame {} ({w}x{h}): {wrong} of {changed} changed px lie outside the damage, within x {x0}..={x1} y {y0}..={y1}; damage {:?}",
                        self.frame_no,
                        damage
                    );
                }
            }
            if let Some(visible) = visible {
                // Drawn pixels the compositor was told nothing is at.
                let mut outside = 0u64;
                for y in 0..h as usize {
                    let cur = &data[y * stride..y * stride + row];
                    if cur.iter().all(|b| *b == 0) {
                        continue;
                    }
                    for (x, px) in cur.chunks_exact(4).enumerate() {
                        if px != [0, 0, 0, 0] && !crate::damage::covers(visible, x as i32, y as i32)
                        {
                            outside += 1;
                        }
                    }
                }
                if outside > 0 {
                    crate::perf::VISIBLE_MISSED.hit();
                    tracing::warn!(
                        "visible-region check: frame {} ({w}x{h}): {outside} drawn px lie outside the region {:?}",
                        self.frame_no,
                        visible
                    );
                }
            }
            check.prev.clear();
            check.prev.reserve(row * h as usize);
            for y in 0..h as usize {
                check
                    .prev
                    .extend_from_slice(&data[y * stride..y * stride + row]);
            }
            check.prev_size = (w, h);
        }
        t.buf.unmap();
    }
}

/// Upload one icon's full mip chain (`ICON_CHAIN_BYTES` of base followed
/// by each downsample) into `layer` of the array texture — one
/// `write_texture` per mip level. Chains are produced by
/// [`crate::apps::with_mips`], so the levels are contiguous and match the
/// texture's `ICON_MIPS`.
/// Layers an icon array grows by when a reserved layer is first needed.
const ICON_GROW_STEP: u32 = 16;

/// The layer count to ALLOCATE for `count` icons, around two guesses of
/// wgpu's GLES backend, which cannot see our explicit D2Array view dimension
/// and guesses the texture's kind from its layer count:
/// - ONE layer is a plain 2D texture, and the `texture_2d_array` sampler
///   reads black — the OPTIONS bar's array with a single notification avatar
///   showed a black square on the GL machines (MacBook, 2026-10-04);
/// - 6 layers is a Cube, and a multiple of 6 above it a CubeArray — the
///   transient "app icons go black" bug on the GL-backend Haswell (Golem
///   #42; the count shifts with app/pending counts, so icons rendered fine
///   until a rescan hit a multiple of 6).
///
/// A pad layer dodges each; harmless on Vulkan.
/// The icon array texture: `layers` of `ICON_SIZE`² with the full mip chain.
fn make_icon_texture(device: &wgpu::Device, layers: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("waverunner.icons"),
        size: wgpu::Extent3d {
            width: ICON_SIZE,
            height: ICON_SIZE,
            depth_or_array_layers: layers,
        },
        mip_level_count: ICON_MIPS,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// The layers every icon array keeps past the entries: the Install
/// section's hits, the pending installs, Files' thumbnails, the minimized.
fn icon_reserved() -> usize {
    crate::nix::RANK_HITS_MAX + crate::nix::PENDING_INSTALL_CAP + crate::thumbs::THUMB_CAP + crate::minimized::MIN_THUMB_CAP
}

fn icon_layers(count: usize) -> u32 {
    let layers = count.max(2) as u32;
    if layers == 6 || (layers > 6 && layers.is_multiple_of(6)) {
        layers + 1
    } else {
        layers
    }
}

fn write_icon_chain(queue: &wgpu::Queue, texture: &wgpu::Texture, layer: u32, chain: &[u8]) {
    write_icon_chain_from(queue, texture, layer, chain, 0);
}

/// [`write_icon_chain`] from mip level `from` on: `chain` holds that level
/// and every smaller one (the levels above it keep what they had).
fn write_icon_chain_from(queue: &wgpu::Queue, texture: &wgpu::Texture, layer: u32, chain: &[u8], from: u32) {
    let _perf = crate::perf::ICON_UPLOAD.time();
    let mut offset = 0usize;
    let mut size = ICON_SIZE >> from;
    for mip in from..ICON_MIPS {
        let len = (size * size * 4) as usize;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: mip,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &chain[offset..offset + len],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size * 4),
                rows_per_image: Some(size),
            },
            wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
        );
        offset += len;
        size /= 2;
    }
}

/// (`round`: how round the corners are drawn — Controls → Rounded corners.)
fn shadow_instance(s: &crate::content::ShadowInst, round: f32) -> ShadowInstance {
    ShadowInstance {
        rect_min: [s.rect.x, s.rect.y],
        rect_max: [s.rect.x + s.rect.w, s.rect.y + s.rect.h],
        color: s.color,
        radius: s.radius * round,
        blur: s.blur,
        edges: s.edges,
    }
}

fn rect_instance(r: &crate::content::RectInst, round: f32) -> RectInstance {
    RectInstance {
        rect_min: [r.rect.x, r.rect.y],
        rect_max: [r.rect.x + r.rect.w, r.rect.y + r.rect.h],
        color: r.color,
        radius: r.radius * round,
        glass: r.glass,
        border: r.border,
        _pad: 0.0,
    }
}

/// A CLIPPED PICTURE's corner (Quick Look's tiles, its video, the editor's
/// still: `icon.wgsl`'s ring in (-1.65, -1.55), the corner in `plate.x`) times
/// the part's — square with its surface (Controls → Rounded corners), as the
/// rects' radii are. Any other icon as it is.
fn clip_corner(mut i: IconInstance, k: f32) -> IconInstance {
    if i.ring < -1.55 && i.ring > -1.65 {
        i.plate[0] *= k;
    }
    i
}

fn icon_instance(i: &crate::content::IconInst) -> IconInstance {
    IconInstance {
        rect_min: [i.rect.x, i.rect.y],
        rect_max: [i.rect.x + i.rect.w, i.rect.y + i.rect.h],
        layer: i.layer,
        tint: i.tint,
        ring: i.ring,
        plate: i.plate,
        rot: 0.0,
        fade: 1.0,
    }
}

/// Words into `buffer` to be shaped in `attrs` — their EMOJI in the colour
/// font, asked for by name. The sans chain finds the smileys in DejaVu Sans
/// first, black outlines ("😀"), and an emoji asked for as one ("❤️", "☀️":
/// the sign with U+FE0F) came out as DejaVu's plain sign and a gap after it
/// (Golem's fonts, 2026-10-29); naming the family is what the emoji picker
/// does too ([`crate::options::EMOJI_FONT`]).
fn set_words(buffer: &mut TextBuffer, fonts: &mut FontSystem, text: &str, attrs: Attrs) {
    match emoji_runs(text) {
        Some(runs) => {
            let emoji = attrs.family(Family::Name(crate::options::EMOJI_FONT));
            let spans = runs.into_iter().map(|(r, is)| (&text[r], if is { emoji } else { attrs }));
            buffer.set_rich_text(fonts, spans, attrs, Shaping::Advanced);
        }
        None => buffer.set_text(fonts, text, attrs, Shaping::Advanced),
    }
}

/// `text` cut where it goes in and out of emoji (true: an emoji's run),
/// or `None` when it has none. An emoji: a pictograph (U+1F300 on: faces,
/// things, flags), or any sign asked for as one (U+FE0F after it; a digit
/// with its keycap); with what joins it (U+200D and the next, a skin tone,
/// U+FE0F, a keycap, a flag's tags).
fn emoji_runs(text: &str) -> Option<Vec<(std::ops::Range<usize>, bool)>> {
    let pictograph = |c: char| {
        matches!(c as u32, 0x1F1E6..=0x1F1FF | 0x1F300..=0x1F64F | 0x1F680..=0x1F6FF | 0x1F7E0..=0x1F7FF | 0x1F900..=0x1FAFF)
    };
    let joins = |c: char| matches!(c as u32, 0xFE0F | 0x200D | 0x20E3 | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F);
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut runs: Vec<(std::ops::Range<usize>, bool)> = Vec::new();
    let mut in_emoji = false;
    for (k, &(i, c)) in chars.iter().enumerate() {
        let next = chars.get(k + 1).map(|&(_, n)| n);
        let after = chars.get(k + 2).map(|&(_, n)| n);
        let keycap = matches!(c, '0'..='9' | '#' | '*') && (next == Some('\u{20E3}') || next == Some('\u{FE0F}') && after == Some('\u{20E3}'));
        let asked = next == Some('\u{FE0F}') && !c.is_ascii();
        let joined = in_emoji && (joins(c) || k > 0 && chars[k - 1].1 == '\u{200D}');
        let is = pictograph(c) || asked || keycap || joined;
        let end = i + c.len_utf8();
        match runs.last_mut() {
            Some((r, was)) if *was == is => r.end = end,
            _ => runs.push((i..end, is)),
        }
        in_emoji = is;
    }
    runs.iter().any(|(_, is)| *is).then_some(runs)
}

/// Resolve a `Label::family` into a glyphon family + weight.
///
/// [`crate::content::FONT_BOLD`] is a sentinel, not a real family name: it
/// means "the default sans, in THE STANDARD's one emphasis" — semibold,
/// [`crate::tokens::WEIGHT_STRONG`] (D2: two weights only, 400 and 600; a
/// sans with no 600, DejaVu, gives its bold). [`crate::content::FONT_MEDIUM`]
/// is the regular 400 (no medium in the standard; it rendered regular before,
/// with no medium face installed). The default sans is the interface's
/// letter, chosen with the faces' index (`font_index::interface_sans`).
/// Everything else is a literal family name.
fn resolve_family(family: Option<&str>) -> (Family<'_>, Weight) {
    match family {
        Some(f) if f == crate::content::FONT_BOLD => (Family::SansSerif, Weight(crate::tokens::WEIGHT_STRONG)),
        Some(f) if f == crate::content::FONT_MEDIUM => (Family::SansSerif, Weight::NORMAL),
        Some(name) => (Family::Name(name), Weight::NORMAL),
        None => (Family::SansSerif, Weight::NORMAL),
    }
}

/// Cache key for a volatile label: everything its shaping depends on but the
/// width bound (see [`VolatileLabel`]) — the SCALE included: a buffer is
/// shaped at `font_px × scale` physical px, and one shaped at another scale
/// is another size. Without it the lock screen's picture of the Wi-Fi pill
/// (`Renderer::capture` at 3×, `stats.rs`) left its symbol in the bar's cache
/// under the bar's own key, and the gear box drew its Wi-Fi symbol three
/// times its size after every unlock (the MacBook, 2026-12-16).
fn volatile_key(label: &crate::content::Label, scale: f32) -> String {
    format!(
        "{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}",
        label.text,
        label.font_px.to_bits(),
        label.line_px.to_bits(),
        label.family.unwrap_or(""),
        scale.to_bits()
    )
}

/// Cache key for a shaped label. Includes the FAMILY as well as the text and
/// size: the same string shaped sans vs Nerd vs bold is three different
/// buffers, and keying on text alone silently served whichever was shaped
/// first (bold hover made that visible). And the line and the SCALE, as
/// [`volatile_key`] does, for the same reason: a size shaped for one is not
/// the size of another.
fn label_key(label: &crate::content::Label, scale: f32) -> String {
    format!(
        "{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}",
        label.text,
        label.font_px.to_bits(),
        label.line_px.to_bits(),
        label.family.unwrap_or(""),
        scale.to_bits()
    )
}

/// A GPU opened for a surface: the instance that made the surface, the
/// adapter that can present to it, the device and its queue.
struct Opened {
    instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

/// What a past start learned: this graphics stack and card have no Vulkan that
/// can drive the GPU, GL is the way (`~/.cache/waverunner/gpu-gl-only`).
struct GlOnly {
    file: std::path::PathBuf,
    stack: String,
}

impl GlOnly {
    fn here() -> Option<Self> {
        let mesa = std::fs::canonicalize("/run/opengl-driver").ok()?;
        let card = crate::dmabuf::compositor_card()?;
        Some(Self {
            file: crate::apps::cache_base().join("waverunner").join("gpu-gl-only"),
            stack: format!("{} {}", mesa.display(), card.display()),
        })
    }

    fn known(&self) -> bool {
        std::fs::read_to_string(&self.file).is_ok_and(|s| s.trim() == self.stack)
    }

    /// Note what this start's ladder ended on. Anything but GL takes the memory
    /// back: Vulkan worked after all, or GL no longer does.
    fn settle(&self, winner: &str) {
        match (winner == "gl only", self.known()) {
            (true, false) => crate::persist::write_text("gpu backend", &self.file, &self.stack),
            (false, true) => {
                let _ = std::fs::remove_file(&self.file);
            }
            _ => {}
        }
    }
}

/// Walk the adapter ladder for `window` on `display` and open the device.
fn open_gpu(
    display: NonNull<std::ffi::c_void>,
    window: NonNull<std::ffi::c_void>,
) -> anyhow::Result<Opened> {
    const ATTEMPTS: [(wgpu::Backends, bool, &str); 3] = [
        // What we want: a real GPU on Vulkan. Vulkan ALONE: asking for
        // GL too made every start also bring up EGL, Mesa's GL driver
        // (libgallium, 60 MB) and two GL contexts on machines that never
        // draw through them — reads a spinning disk pays for at login
        // (ThinkPad, 2026-10-01). LLVM still loads on most machines
        // (RADV and lavapipe link it). A machine without a usable Vulkan
        // GPU reaches GL on the next rung, as before.
        (wgpu::Backends::VULKAN, false, "gpu"),
        // Some stacks present fine on GL while their Vulkan surface path
        // is broken; asking for GL alone changes which one is picked.
        // MUST come before the software fallback: on pre-Skylake Intel
        // (Haswell — "Vulkan support is incomplete") the only Vulkan
        // adapter mesa offers is llvmpipe, so the attempt above yields a
        // CPU rasterizer while a perfectly good REAL GPU sits on the GL
        // path (crocus). Found live on a 2013 MacBook Air: the whole
        // shell was software-rendered (menubox = 80% CPU) until GL was
        // tried before accepting CPU (2026-09-02).
        (wgpu::Backends::GL, false, "gl only"),
        // Anything at all, including lavapipe/llvmpipe on the CPU. Slow
        // (the F12 throttle exists for exactly this) but it is a desktop.
        (
            wgpu::Backends::from_bits_truncate(
                wgpu::Backends::VULKAN.bits() | wgpu::Backends::GL.bits(),
            ),
            true,
            "software fallback",
        ),
    ];

    // A machine whose Vulkan cannot drive its GPU (all of pre-Skylake Intel) pays
    // for the first rung at every start: 3.9 s of a spinning disk's login on the
    // ASUS X550LC, before GL even begins (2026-10-31). Its answer is kept per
    // graphics stack and card; another Mesa or card asks again.
    let gl_only = GlOnly::here();
    let mut winner = "";
    let mut chosen: Option<(wgpu::Surface<'static>, wgpu::Adapter)> = None;
    // The instance must outlive the surface it created; hold the winning
    // one until the device is built below.
    let mut _live_instance: Option<wgpu::Instance> = None;
    for (backends, force_fallback_adapter, label) in ATTEMPTS {
        if label == "gpu" && gl_only.as_ref().is_some_and(GlOnly::known) {
            tracing::info!("renderer: no Vulkan GPU on this stack (a past start found out): straight to GL");
            continue;
        }
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends,
            ..Default::default()
        });
        // SAFETY: both handles point at live Wayland objects owned by
        // App, which outlives the renderer and drops it first.
        let surface = match unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
                    display,
                )),
                raw_window_handle: RawWindowHandle::Wayland(WaylandWindowHandle::new(
                    window,
                )),
            })
        } {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("renderer: no surface via {label}: {e}");
                continue;
            }
        };
        match pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            force_fallback_adapter,
        })) {
            Some(adapter) => {
                // A CPU rasterizer only counts on the explicit software
                // attempt — a non-fallback attempt returning one (mesa's
                // llvmpipe posing as the Vulkan adapter on old Intel)
                // must keep looking so a real GPU on another backend
                // gets its turn.
                if !force_fallback_adapter
                    && adapter.get_info().device_type == wgpu::DeviceType::Cpu
                {
                    tracing::warn!(
                        "renderer: {label} offered a CPU adapter ({}); trying next backend",
                        adapter.get_info().name
                    );
                    continue;
                }
                tracing::info!("renderer: adapter via {label}: {:?}", adapter.get_info());
                chosen = Some((surface, adapter));
                winner = label;
                _live_instance = Some(instance);
                break;
            }
            None => tracing::warn!("renderer: no adapter via {label}"),
        }
    }
    if let Some(gl_only) = &gl_only {
        gl_only.settle(winner);
    }
    let (surface, adapter) = chosen.ok_or_else(|| {
        anyhow!("no GPU or software adapter could present to the surface (is vulkan-loader on LD_LIBRARY_PATH?)")
    })?;
    let (device, queue) = pollster::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: Some("waverunner"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits {
                // Allow surface expansion to full screen height (>2048 on 4K displays).
                max_texture_dimension_2d: MAX_TEXTURE_SIDE,
                // The icon array is one texture layer per app icon plus a
                // reserved block (rank hits + pending installs + thumbs +
                // minimized = 113). downlevel_defaults() caps
                // texture_array_layers at
                // 256, so a machine with ~160+ .desktop entries overflowed
                // it — create_texture("waverunner.icons") panicked the
                // daemon on cold start (267 layers on a 170-app machine,
                // 2026-09-01). Request what the adapter actually offers
                // (2048 on any real GPU, incl. this Iris Xe / RTX 4050);
                // this never exceeds hardware, so device creation is safe.
                max_texture_array_layers: adapter.limits().max_texture_array_layers,
                ..wgpu::Limits::downlevel_defaults()
            },
            // Small device-memory blocks (8 MB, growing to 64): the
            // default hint, Performance, takes GPU memory 128 MB at a
            // time — sized for a game, and most of what the shell held
            // on the Acer (night audit, 2026-10-04).
            memory_hints: wgpu::MemoryHints::MemoryUsage,
        },
        None,
    ))
    .context("wgpu device request failed")?;
    // wgpu's answer to an error nobody asked to catch is a panic, and
    // a panic ends the shell. On 2026-10-20 the dev box lost its dock
    // right after "swapchain acquire timed out; recreating it", as
    // Hyprland's overview took the screen ("i have no shell now"),
    // with the reason on a stderr nobody reads. Logged instead: that
    // frame is lost, the next acquire recreates the swapchain.
    device.on_uncaptured_error(Box::new(gpu_error));
    let live_instance =
        _live_instance.ok_or_else(|| anyhow!("the chosen adapter has no instance"))?;
    Ok(Opened { instance: live_instance, surface, adapter, device, queue })
}

/// The shaders, pipelines, layouts and samplers for `device` and the
/// surface `format` (see [`Pipelines`]).
fn build_pipelines(device: &wgpu::Device, format: wgpu::TextureFormat) -> Pipelines {
    let globals_layout =
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("waverunner.globals"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
    let blend = wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
    };
    let target = [Some(wgpu::ColorTargetState {
        format,
        blend: Some(blend),
        write_mask: wgpu::ColorWrites::ALL,
    })];

    // Top-edge shadow pipeline (instanced gradient bands). Shares the
    // globals bind group and premultiplied blend target with the rects.
    let shadow_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("waverunner.edge_shadow"),
        source: wgpu::ShaderSource::Wgsl(
            include_str!("shaders/edge_shadow.wgsl").into(),
        ),
    });
    let shadow_layout =
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("waverunner.shadow"),
            bind_group_layouts: &[&globals_layout],
            push_constant_ranges: &[],
        });
    let shadow_pipeline =
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("waverunner.shadow"),
            layout: Some(&shadow_layout),
            vertex: wgpu::VertexState {
                module: &shadow_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<ShadowInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x2, 1 => Float32x2, 2 => Float32x4,
                        3 => Float32, 4 => Float32, 5 => Float32x4
                    ],
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shadow_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &target,
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

    // Rounded-rect pipeline (instanced SDF quads).
    let rect_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("waverunner.rounded_rect"),
        source: wgpu::ShaderSource::Wgsl(
            include_str!("shaders/rounded_rect.wgsl").into(),
        ),
    });
    let rect_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("waverunner.rect"),
        bind_group_layouts: &[&globals_layout],
        push_constant_ranges: &[],
    });
    let rect_pipeline =
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("waverunner.rect"),
            layout: Some(&rect_layout),
            vertex: wgpu::VertexState {
                module: &rect_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<RectInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32,
                        4 => Float32, 5 => Float32
                    ],
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &rect_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &target,
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

    // Icon pipeline (instanced textured quads over a texture array).
    let icon_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("waverunner.icon"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/icon.wgsl").into()),
    });
    let icon_bind_layout =
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("waverunner.icons"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float {
                            filterable: true,
                        },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
    let icon_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("waverunner.icon"),
        bind_group_layouts: &[&globals_layout, &icon_bind_layout],
        push_constant_ranges: &[],
    });
    let icon_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("waverunner.icon"),
        layout: Some(&icon_layout),
        vertex: wgpu::VertexState {
            module: &icon_shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<IconInstance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x2, 1 => Float32x2, 2 => Uint32, 3 => Float32x4, 4 => Float32,
                    5 => Float32x4, 6 => Float32, 7 => Float32
                ],
            }],
        },
        fragment: Some(wgpu::FragmentState {
            module: &icon_shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &target,
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview: None,
        cache: None,
    });
    let icon_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("waverunner.icons"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        // Trilinear across the mip chain so minified icons (the small
        // size level, and magnification transitions) stay clean.
        mipmap_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });

    // Blit pipeline: copies the offscreen scene texture to the screen
    // (and, later, samples the blurred copy for the box backdrop).
    let blit_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("waverunner.blit"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/blit.wgsl").into()),
    });
    let blit_layout =
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("waverunner.blit"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float {
                            filterable: true,
                        },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
    let blit_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("waverunner.blit"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let blit_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("waverunner.blit"),
        bind_group_layouts: &[&blit_layout],
        push_constant_ranges: &[],
    });
    // Replace blend: write the (premultiplied) source pixels verbatim.
    let blit_target = [Some(wgpu::ColorTargetState {
        format,
        blend: None,
        write_mask: wgpu::ColorWrites::ALL,
    })];
    let blit_pipeline =
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("waverunner.blit"),
            layout: Some(&blit_pl),
            vertex: wgpu::VertexState {
                module: &blit_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &blit_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &blit_target,
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
    // Box frosted backdrop: samples/blurs the scene texture over the box
    // region, premultiplied "over" blend (same as the scene pipelines).
    let backdrop_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("waverunner.box-backdrop"),
        source: wgpu::ShaderSource::Wgsl(
            include_str!("shaders/box_backdrop.wgsl").into(),
        ),
    });
    let backdrop_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("waverunner.box-backdrop"),
        bind_group_layouts: &[&blit_layout],
        push_constant_ranges: &[],
    });
    let box_backdrop_pipeline =
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("waverunner.box-backdrop"),
            layout: Some(&backdrop_pl),
            vertex: wgpu::VertexState {
                module: &backdrop_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<BoxBackdropInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x2, 1 => Float32x2, 2 => Float32, 3 => Float32x2
                    ],
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &backdrop_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &target,
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

    // Box erase: multiplies the box region by (1 - coverage) so the
    // backdrop fill replaces the sharp base rather than stacking on it.
    let erase_blend = wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
    };
    let erase_target = [Some(wgpu::ColorTargetState {
        format,
        blend: Some(erase_blend),
        write_mask: wgpu::ColorWrites::ALL,
    })];
    let box_erase_pipeline =
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("waverunner.box-erase"),
            layout: Some(&backdrop_pl),
            vertex: wgpu::VertexState {
                module: &backdrop_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<BoxBackdropInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x2, 1 => Float32x2, 2 => Float32, 3 => Float32x2
                    ],
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &backdrop_shader,
                entry_point: Some("fs_erase"),
                compilation_options: Default::default(),
                targets: &erase_target,
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

    let blur_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("waverunner.blur"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/blur.wgsl").into()),
    });
    // Replace-blend (overwrite the target); both passes share the layout.
    let blur_target = [Some(wgpu::ColorTargetState {
        format,
        blend: None,
        write_mask: wgpu::ColorWrites::ALL,
    })];
    let make_blur_pipeline = |entry: &str| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("waverunner.blur"),
            layout: Some(&blit_pl),
            vertex: wgpu::VertexState {
                module: &blur_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &blur_shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets: &blur_target,
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        })
    };
    let blur_pipeline_h = make_blur_pipeline("fs_horizontal");
    let blur_pipeline_v = make_blur_pipeline("fs_vertical");
    Pipelines {
        format,
        globals_layout,
        shadow_pipeline,
        rect_pipeline,
        icon_pipeline,
        icon_bind_layout,
        icon_sampler,
        blit_pipeline,
        blit_layout,
        blit_sampler,
        box_backdrop_pipeline,
        box_erase_pipeline,
        blur_pipeline_h,
        blur_pipeline_v,
    }
}

/// The GPU opened AHEAD of the dock's first frame (`warm_gpu`): the device
/// took 40 ms and the pipelines 30 on the dev box, all of it in the first
/// turn (2026-10-29). Opened on a thread while the shell loads the rest,
/// taken by the dock's first [`Renderer::new_with`].
pub(crate) struct WarmGpu {
    /// The surface it was opened for: another surface starts from nothing.
    pub(crate) surface_id: wayland_client::backend::ObjectId,
    instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipelines: Option<Pipelines>,
    /// The dock's icon array, made ahead on the GL backend (where it is
    /// made whole and its making is 66–126 ms of the first frame on a
    /// Haswell): the texture and its layers, enough for 200 entries; a
    /// landing that needs more makes its own.
    icon_texture: Option<(wgpu::Texture, u32)>,
}

/// The entries the icon array made ahead has room for (plus the reserved
/// tail every array carries).
const WARM_ICON_ENTRIES: usize = 200;

/// The font system made ahead of the first renderer (`warm_fonts`), until
/// `shared_text` takes it.
static FONTS_AHEAD: std::sync::Mutex<Option<std::thread::JoinHandle<FontSystem>>> = std::sync::Mutex::new(None);

/// Make the font system on a thread of its own, from the start of the
/// process: the faces' index read and the matching tables made (19 ms on
/// the loop otherwise), taken by the first renderer's `shared_text`.
pub(crate) fn warm_fonts() {
    let spawned = std::thread::Builder::new().name("fonts-warm".into()).spawn(|| {
        let mut fonts = FontSystem::new_with_locale_and_db(
            crate::font_index::locale(),
            crate::font_index::database(),
        );
        // The faces the first frames wear, loaded here: a font file is read
        // and parsed the first time it shapes (the bar's first frame paid
        // for sans, its strong weight, mono and the colour emoji).
        let mut buffer = TextBuffer::new(&mut fonts, Metrics::new(crate::tokens::TYPE_TITLE, 20.0));
        let strong = Weight(crate::tokens::WEIGHT_STRONG);
        let faces = [
            (Family::SansSerif, Weight::NORMAL),
            (Family::SansSerif, strong),
            (Family::Monospace, Weight::NORMAL),
            (Family::Name(crate::options::EMOJI_FONT), Weight::NORMAL),
        ];
        for (family, weight) in faces {
            let attrs = Attrs::new().family(family).weight(weight);
            buffer.set_text(&mut fonts, "Golem 0123456789 Search ñ 😀", attrs, Shaping::Advanced);
            buffer.shape_until_scroll(&mut fonts, false);
        }
        fonts
    });
    if let (Ok(handle), Ok(mut slot)) = (spawned, FONTS_AHEAD.lock()) {
        *slot = Some(handle);
    }
}

/// The two Wayland handles a surface is made from, carried to the thread.
struct RawWl {
    display: NonNull<std::ffi::c_void>,
    window: NonNull<std::ffi::c_void>,
}
// SAFETY: libwayland-client is thread-safe and the Vulkan/EGL surface made
// from these has a queue of its own; both objects outlive the thread (App
// holds them and takes the result before the surface could go).
unsafe impl Send for RawWl {}

/// Open the GPU for `wl_surface` on a thread of its own (see [`WarmGpu`]);
/// `None` when no thread could be made. Failing there is no failure of the
/// shell: the renderer opens its own then.
pub(crate) fn warm_gpu(
    conn: &Connection,
    wl_surface: &WlSurface,
) -> Option<std::thread::JoinHandle<anyhow::Result<WarmGpu>>> {
    let raw = RawWl {
        display: NonNull::new(conn.backend().display_ptr().cast())?,
        window: NonNull::new(wl_surface.id().as_ptr().cast())?,
    };
    let surface_id = wl_surface.id();
    std::thread::Builder::new()
        .name("gpu-warm".into())
        .spawn(move || {
            let started = Instant::now();
            let _no_vblank_wait = NoVblankWait::arm();
            let raw = raw;
            let opened = open_gpu(raw.display, raw.window)?;
            let t_device = started.elapsed();
            let format = opened.surface.get_capabilities(&opened.adapter).formats.first().copied();
            let pipelines = format.map(|f| build_pipelines(&opened.device, f));
            let t_pipes = started.elapsed();
            let icon_texture = (opened.adapter.get_info().backend == wgpu::Backend::Gl).then(|| {
                let layers = icon_layers(WARM_ICON_ENTRIES + icon_reserved());
                (make_icon_texture(&opened.device, layers), layers)
            });

            tracing::info!(
                "renderer: the GPU opened ahead in {} ms (device {}, pipelines {}, icon array {})",
                started.elapsed().as_millis(),
                t_device.as_millis(),
                t_pipes.saturating_sub(t_device).as_millis(),
                started.elapsed().saturating_sub(t_pipes).as_millis()
            );
            Ok(WarmGpu {
                surface_id,
                instance: opened.instance,
                surface: opened.surface,
                adapter: opened.adapter,
                device: opened.device,
                queue: opened.queue,
                pipelines,
                icon_texture,
            })
        })
        .ok()
}

/// Never wait on the compositor inside present.
///
/// The GL path (the MacBook's crocus, and any machine the ladder drops to GL)
/// presents with eglSwapBuffers. At EGL's default swap interval of 1, Mesa
/// blocks there until the compositor's frame callback for the previous frame
/// arrives. Every frame is already paced by frame callbacks (`frame()` only
/// draws on one), so this second wait only stalls the event loop. During the
/// box's open/close the loop sat in present for 0.5-1.7 s at a time,
/// Super+Space presses queued behind it and replayed for seconds (Max,
/// 2026-09-29: "the dock gets stuck").
///
/// Mesa takes its default interval from `vblank_mode` when the EGL display
/// initializes, which happens while `Renderer::new` builds the surface. So it
/// is set for exactly that span and removed on drop, on every path: apps the
/// dock launches must never inherit it. Vulkan ignores it, and a value the
/// user set is left alone.
struct NoVblankWait(bool);

impl NoVblankWait {
    fn arm() -> Self {
        let armed = std::env::var_os("vblank_mode").is_none();
        if armed {
            std::env::set_var("vblank_mode", "0");
        }
        Self(armed)
    }
}

impl Drop for NoVblankWait {
    fn drop(&mut self) {
        if self.0 {
            std::env::remove_var("vblank_mode");
        }
    }
}

#[cfg(test)]
mod width_slack {
    use super::WIDTH_SLACK;
    use glyphon::cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping};

    /// How many lines `text` takes at `px`, laid out in a box `width` wide.
    fn lines(fs: &mut FontSystem, text: &str, px: f32, width: f32) -> usize {
        let mut b = Buffer::new(fs, Metrics::new(px, px * 1.3));
        b.set_size(fs, Some(width), Some(px * 1.3));
        b.set_text(fs, text, Attrs::new().family(Family::SansSerif), Shaping::Advanced);
        b.shape_until_scroll(fs, false);
        b.lines.iter().map(|l| l.layout_opt().as_ref().map_or(0, Vec::len)).sum()
    }

    /// The dock's path: a pill measured at the logical size, the label shaped
    /// at the physical size into a box of the measured width × the scale.
    /// Without the slack the last glyph wraps away at some scales (the ASUS's
    /// 0.67: "Searc"); with it, never.
    #[test]
    fn a_label_in_a_box_of_its_own_measured_width_never_wraps() {
        if std::env::var_os("FONTCONFIG_FILE").is_none() && !std::path::Path::new("/etc/fonts/fonts.conf").exists() {
            eprintln!("no fontconfig here: skipped");
            return;
        }
        let mut fs = FontSystem::new();
        let mut wrapped_bare = 0;
        for text in ["Search", "Buscar", "Standard Files", "Cancel", "100%", "14:09", "Colours on the web", "Colores en la web", "Catppuccin"] {
            let measured = {
                let mut b = Buffer::new(&mut fs, Metrics::new(15.0, 19.5));
                b.set_text(&mut fs, text, Attrs::new().family(Family::SansSerif), Shaping::Advanced);
                b.shape_until_scroll(&mut fs, false);
                b.layout_runs().map(|r| r.line_w).fold(0.0, f32::max)
            };
            for scale in [0.5f32, 0.6666667, 0.75, 0.8, 1.0, 1.25, 1.5, 1.6666666, 2.0] {
                // The pill's own arithmetic (content.rs): padding added to make
                // the pill, taken off again for the label's box — a round trip
                // that need not come back to the same float.
                let pad = crate::options::PILL_PAD_X * scale;
                let (px, width) = (15.0 * scale, ((measured + 2.0 * pad) - 2.0 * pad) * scale);
                if lines(&mut fs, text, px, width) > 1 {
                    wrapped_bare += 1;
                }
                assert_eq!(lines(&mut fs, text, px, width + WIDTH_SLACK), 1, "{text:?} at {scale} wraps with the slack");
            }
        }
        eprintln!("bare boxes that wrapped: {wrapped_bare}");
    }
}

#[cfg(test)]
mod emoji_words {
    use super::{emoji_runs, set_words};
    use glyphon::cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics};

    fn emoji_of(text: &str) -> Vec<&str> {
        emoji_runs(text).unwrap_or_default().into_iter().filter(|(_, is)| *is).map(|(r, _)| &text[r]).collect()
    }

    #[test]
    fn an_emoji_is_cut_out_whole_and_a_plain_sign_is_left_alone() {
        assert_eq!(emoji_of("😀 Smile"), ["😀"]);
        assert_eq!(emoji_of("❤️ Love ❤ plain"), ["❤\u{fe0f}"]);
        assert_eq!(emoji_of("👍🏽 ok 🇦🇷"), ["👍🏽", "🇦🇷"]);
        assert_eq!(emoji_of("👨\u{200d}👩\u{200d}👧 family"), ["👨\u{200d}👩\u{200d}👧"]);
        assert_eq!(emoji_of("1️⃣ first, 2 second"), ["1\u{fe0f}\u{20e3}"]);
        assert!(emoji_runs("Café ★ ♪ → ✓ 100% #1").is_none());
        assert!(emoji_runs("\u{f07b} Nerd folder").is_none());
    }

    /// On fonts with the colour emoji (Golem's), every emoji is shaped in
    /// it, none is missing, and the words around it stay in the sans.
    #[test]
    fn an_emoji_comes_out_in_the_colour_font() {
        let mut fs = FontSystem::new();
        if !fs.db().faces().any(|f| f.families.iter().any(|(n, _)| n == crate::options::EMOJI_FONT)) {
            eprintln!("no {} here: skipped", crate::options::EMOJI_FONT);
            return;
        }
        for text in ["😀 Smile", "❤️ Love", "☀️ sun", "👍🏽 ok", "🇦🇷 Arg", "🎉 party", "Lo-fi 🎧 beats 🔥"] {
            let mut b = Buffer::new(&mut fs, Metrics::new(15.0, 19.5));
            b.set_size(&mut fs, Some(800.0), Some(40.0));
            set_words(&mut b, &mut fs, text, Attrs::new().family(Family::SansSerif));
            b.shape_until_scroll(&mut fs, false);
            for run in b.layout_runs() {
                for g in run.glyphs.iter() {
                    let piece = &run.text[g.start..g.end];
                    let family = fs.db().face(g.font_id).map(|f| f.families[0].0.clone()).unwrap_or_default();
                    let emoji = emoji_of(piece).len() == 1;
                    assert_ne!(g.glyph_id, 0, "{piece:?} of {text:?} is missing in {family}");
                    assert_eq!(emoji, family == crate::options::EMOJI_FONT, "{piece:?} of {text:?} came out in {family}");
                }
            }
        }
    }
}

#[cfg(test)]
mod label_keys {
    use super::{label_key, volatile_key};
    use crate::content::Label;

    fn wifi(font_px: f32) -> Label {
        Label {
            text: "\u{f0922}".to_owned(),
            pos: (40.0, 2.0),
            max_w: font_px * 2.0,
            font_px,
            line_px: font_px * 1.2,
            centered: true,
            dim: false,
            cache: false,
            family: Some(crate::options::NERD),
            color: None,
            clip: None,
        }
    }

    /// The gear box's Wi-Fi symbol and the lock screen's picture of it: the
    /// same label, shaped at the bar's scale and at the picture's (3×). One
    /// key for both drew the box's symbol at 3× after an unlock (2026-12-16).
    #[test]
    fn a_label_shaped_at_another_scale_is_another_buffer() {
        let l = wifi(23.75);
        assert_ne!(volatile_key(&l, 1.0), volatile_key(&l, 3.0));
        assert_ne!(label_key(&l, 1.0), label_key(&l, 3.0));
        assert_eq!(volatile_key(&l, 1.0), volatile_key(&wifi(23.75), 1.0));
        assert_eq!(label_key(&l, 1.25), label_key(&wifi(23.75), 1.25));
    }

    /// The line is part of the shaping (its height places the glyphs), so it is
    /// part of the key: a label cached at one line height is not another's.
    #[test]
    fn a_label_with_another_line_is_another_buffer() {
        let l = wifi(19.0);
        let mut taller = wifi(19.0);
        taller.line_px = 30.0;
        assert_ne!(label_key(&l, 1.0), label_key(&taller, 1.0));
        assert_ne!(volatile_key(&l, 1.0), volatile_key(&taller, 1.0));
    }
}

#[cfg(test)]
mod remakes {
    use super::{remake_now, Remade};
    use std::time::{Duration, Instant};

    #[test]
    fn a_lost_surface_is_made_again_at_once_then_after_a_growing_pause() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        let first = remake_now(None, t0).expect("at once");
        assert_eq!(first.n, 1);
        assert_eq!(remake_now(Some(first), s(4)), None, "lost again within 5 s: it waits");
        let second = remake_now(Some(first), s(5)).expect("after 5 s");
        assert_eq!(second.n, 2);
        assert_eq!(remake_now(Some(second), s(5 + 9)), None, "then 10 s");
        let third = remake_now(Some(second), s(15)).expect("after 10 s");
        // …20, 40, then never more than a minute.
        let mut r = third;
        for _ in 0..6 {
            let next = remake_now(Some(r), r.at + Duration::from_secs(60)).expect("a minute at the most");
            assert_eq!(next.n, r.n + 1);
            r = next;
        }
        assert_eq!(remake_now(Some(r), r.at + Duration::from_secs(59)), None);
    }

    #[test]
    fn a_quiet_two_minutes_and_it_starts_over() {
        let t0 = Instant::now();
        let deep = Remade { at: t0, n: 7 };
        assert_eq!(remake_now(Some(deep), t0 + Duration::from_secs(120)).map(|r| r.n), Some(1));
    }
}

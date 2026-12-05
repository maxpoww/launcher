//! PRINT TAKES THE WHOLE SCREEN AT ONCE (Max, 2026-11-16, the third round on
//! the capture tool: "the print key takes a full screen and shows on the card
//! pill (the main) kind of how we show a notification, the user can click to
//! edit the screenshot (section, window, etc) or let it save as is (2 s later
//! it goes away to the parent (the card pill)). also start recording by
//! holding the print key for 1.5 s"; agreed with him the same night: about
//! four seconds and held while the pointer is on it, an edit REPLACES the
//! whole-screen file, a tap of Print stops a running recording).
//!
//! THE KEY (`Press`, a small state machine with the time handed in). Golem's
//! hyprland.lua says when it goes down and when it comes up:
//! - `capture press`: a recording that runs is STOPPED, and that is all (the
//!   release after it does nothing). Else the screen the pointer is on is
//!   taken NOW (`grim -o`, off the loop; whatever of the tool or of an
//!   earlier preview is on the screen is taken off first and its frame
//!   given `HIDE_FIRST` to be shown), together with the windows that are on
//!   it at that moment.
//! - `capture release` before `HOLD`: the shot IS the screenshot.
//! - `HOLD` (1.5 s) with the key still down: the shot is dropped — never
//!   saved, never on the clipboard — and the screen recording starts (the
//!   whole screen, as `record start`); the release that follows does
//!   nothing. From `SIGN_FROM` (300 ms) of holding the card's long pill
//!   comes out saying so, filling as the task pill does until the recording
//!   starts: the hold is a shortcut BESIDE the visible controls (the card's
//!   Record button, the tool's Video), with a sign while it is held. The
//!   timer exists only while the key is down.
//! - `capture shot`: press and release in one (a keyboard whose Print cannot
//!   be held; a rig).
//!
//! THE SCREENSHOT, once it is one: on the clipboard and in Pictures →
//! Screenshots at once, as ever — and NO notification: THE PREVIEW is the
//! word. The card's long pill (`clipboard.rs::push_clip_pill`, the pill that
//! shows the card's last thing on hover) comes out of the card's pill by
//! itself, as the bell's does for a new notification, with a small picture of
//! the shot (the clipboard's own thumbnails, in the bar's icon array), the
//! word `Screenshot` and a × at its end. It stays `PREVIEW_FOR`, then folds
//! back into the card's pill; under the pointer its time STANDS STILL and
//! goes on from where it stood when the pointer leaves (`preview_left`). A
//! CLICK on it opens THE EDITOR; its × throws the shot away (the file is
//! deleted). A second Print meanwhile settles the first as it is and takes
//! its place.
//!
//! QUICK (2026-11-17, Max: "two secs between I press the key and the pill
//! shows up… that is damn slow"). On the dev box's 3200 × 2000 screen
//! `grim`'s PNG took 1.3 s at its lightest compression and up to 6.7 s at
//! its default (low-power mode), and the preview waited for it, a decode, a
//! resize, the clipboard and the file. Now the screen is taken RAW (`grim -t
//! ppm`, 0.3 s there; `read_ppm`) and the preview comes out of those pixels
//! at once (`prepare`: the small picture by a box filter, a little PNG of it
//! for the pill's thumbnail); the PNG — the fastest compression, `png_rgb` —,
//! the clipboard and the file follow off the loop (`keep_shot`). The file is
//! therefore a moment behind the preview: `Kept::file` is set when it lands,
//! a × before that drops it as it lands (`dropped`), the editor's Save waits
//! for it (`file_within`). The log says each step's time after the key.
//!
//! THE SHOT, BIGGER, ON HOVER (the fourth round, the same night: the pill's
//! thumbnail is too small to judge a shot by). With the pointer on the
//! preview the long pill GROWS DOWN into a box holding the shot at about
//! `HANG_W` (never wider than a third of the screen, the shot's own shape) —
//! the way the clipboard's box grows down out of this very pill, the
//! lightest idiom there is that can hold a picture: the same pill, rect
//! (`clip_geom`), motion, corner and fill (`push_clip_pill` takes
//! `capture_hang_t` beside its own `expand_t`), no surface and no layer of
//! its own. The picture is a copy of the shot made at that size off the loop
//! as the shot lands (`Kept::small`), shown through the bar renderer's one
//! big picture (`set_video_frame`), not the thumbnail blown up. The pointer
//! away and it folds, and the preview's own time goes on from there; a
//! click on the picture is a click on the pill (the editor); the × stays on
//! the pill's row. A Print, or the live tool opening, takes pill AND picture
//! off in one step, at once (`capture_preview_off_now`), before anything is
//! taken. One clock while it moves (`schedule_tick`), none at rest.
//!
//! THE EDITOR is the capture tool (`capture.rs`) over the FROZEN shot
//! (`Tool::still`): the shot is drawn whole on the tool's surface, pixel for
//! pixel (the renderer's one big picture, `Renderer::set_video_frame`: no
//! tiles, no mips, the screen's own pixels on the screen's own pixels), under
//! the dim; the banner's pills are `Region · Window · Screen · Copy text`
//! (nothing of a film here), the windows offered are the ones that were on
//! the screen WHEN THE SHOT WAS TAKEN, and the button by the selection says
//! `Save`: the kept PNG is cut in process (`crop_px`, `cut`; off the loop),
//! written OVER the whole-screen file under the same name (`part_beside`,
//! then a rename) and put on the clipboard in the whole one's place. `Screen`
//! + Save, Escape or the round pill leave the shot as it was taken.
//!
//! Rig: `capture press|release|shot`, `capture preview click|close|state|
//! hover|unhover` (the pointer on the preview, and off it),
//! `capture edit` (the editor on the shot whose preview is out).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use tracing::{info, warn};

use crate::capture::{Area, Screen, Stacked};
use crate::content::{IconInst, Label, Rect, RectInst, Scene};
use crate::i18n::{fill, tr};
use crate::options::{PillId, FONT_PX, LINE_PX, NERD, PILL_PAD_X};
use crate::record::Aim;
use crate::App;

/// The key held this long is a recording, not a screenshot.
pub(crate) const HOLD: Duration = Duration::from_millis(1500);
/// From here on a held key shows its sign.
pub(crate) const SIGN_FROM: Duration = Duration::from_millis(300);
/// How long the preview stays out by itself.
pub(crate) const PREVIEW_FOR: Duration = Duration::from_secs(4);
/// …and the least it stays after the pointer left it.
const PREVIEW_AFTER_HAND: Duration = Duration::from_millis(1200);
/// How often a preview that is out looks at whether to fold (ms).
const PREVIEW_LOOK: u64 = 250;
/// What of ours was on the screen is given this long to be off it (ms).
const HIDE_FIRST: u64 = 150;
/// The hanging picture: how wide at the bar's scale (and never wider than
/// this share of the screen), the air round it in its box, its own corner.
const HANG_W: f32 = 360.0;
const HANG_SHARE: f32 = 1.0 / 3.0;
const HANG_PAD: f32 = 6.0;
const HANG_CORNER: f32 = crate::tokens::RADIUS_CONTROL;
/// The sign's frames while the key is held (ms).
const SIGN_FRAME: u64 = 33;
/// fa-camera, where a preview's picture is not there yet; fa-video-camera,
/// the hold's sign.
const GLYPH_SHOT: &str = "\u{f030}";
const GLYPH_FILM: &str = "\u{f03d}";

/// What a press of the key asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnPress {
    /// A recording runs: stop it (and the release that follows is nothing).
    StopRecording,
    /// Take the screen now; what becomes of it is the release's to say.
    Shoot,
}

/// THE KEY: down since when, and whether its release still means anything.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Press {
    down: Option<Instant>,
    /// This press is spoken for (it stopped a recording, or became one).
    spent: bool,
    /// Counts presses: a timer armed for one does nothing for the next.
    pub(crate) n: u64,
}

impl Press {
    /// The key went down at `now`. `None`: it was down already (a repeat).
    pub(crate) fn press(&mut self, now: Instant, recording: bool) -> Option<OnPress> {
        if self.down.is_some() {
            return None;
        }
        self.n += 1;
        self.down = Some(now);
        self.spent = recording;
        Some(if recording {
            OnPress::StopRecording
        } else {
            OnPress::Shoot
        })
    }

    /// The key came up at `now`. True: the shot taken at its press is the
    /// screenshot. False: nothing (it stopped a recording, it became one, or
    /// it was never down).
    pub(crate) fn release(&mut self, now: Instant) -> bool {
        let Some(down) = self.down.take() else {
            return false;
        };
        !std::mem::take(&mut self.spent) && now.duration_since(down) < HOLD
    }

    /// Whether press `n`, still down at `now`, has been held long enough to
    /// be a recording — said once: the press is spent with it.
    pub(crate) fn held_enough(&mut self, n: u64, now: Instant) -> bool {
        let due =
            self.n == n && !self.spent && self.down.is_some_and(|d| now.duration_since(d) >= HOLD);
        self.spent |= due;
        due
    }

    /// How far the hold's sign is at `now`: none before `SIGN_FROM` (a tap
    /// shows nothing), then 0 → 1 at `HOLD`.
    pub(crate) fn sign(&self, now: Instant) -> Option<f32> {
        let held = now.duration_since(self.down.filter(|_| !self.spent)?);
        (held >= SIGN_FROM).then(|| {
            ((held - SIGN_FROM).as_secs_f32() / (HOLD - SIGN_FROM).as_secs_f32()).clamp(0.0, 1.0)
        })
    }

    pub(crate) fn is_down(&self) -> bool {
        self.down.is_some()
    }
}

/// Region `a` of a screen `logical` big, in the pixels of its picture `px`
/// big: `(x, y, w, h)`. Each edge is rounded on its own (so two regions that
/// meet on the screen meet in the picture, whatever the scale — 0.75, 1.6),
/// kept inside the picture, and never empty.
pub(crate) fn crop_px(a: Area, logical: (i32, i32), px: (u32, u32)) -> (u32, u32, u32, u32) {
    let (sx, sy) = (
        f64::from(px.0) / f64::from(logical.0.max(1)),
        f64::from(px.1) / f64::from(logical.1.max(1)),
    );
    let edge = |v: i32, s: f64, most: u32| ((f64::from(v) * s).round().max(0.0) as u32).min(most);
    let (x0, y0) = (
        edge(a.x, sx, px.0.saturating_sub(1)),
        edge(a.y, sy, px.1.saturating_sub(1)),
    );
    let (x1, y1) = (
        edge(a.x + a.w, sx, px.0).max(x0 + 1),
        edge(a.y + a.h, sy, px.1).max(y0 + 1),
    );
    (
        x0,
        y0,
        (x1 - x0).min(px.0.saturating_sub(x0)).max(1),
        (y1 - y0).min(px.1.saturating_sub(y0)).max(1),
    )
}

/// THE BANNER LEFT OUT (Controls → Screenshots → Banner off): how many of
/// a picture's rows the banner's strip is — `strip` logical pixels at the
/// top of a screen `logical_h` tall, shot at `px_h` rows (the output's
/// scale: 0.75, 1.6…). Rounded UP: a row the banner's edge passes through is
/// the banner's. Never the whole picture.
pub(crate) fn strip_px(strip: i32, logical_h: i32, px_h: u32) -> u32 {
    if strip <= 0 || logical_h <= 0 || px_h == 0 {
        return 0;
    }
    let rows = (f64::from(strip) * f64::from(px_h) / f64::from(logical_h) - 1e-6)
        .ceil()
        .max(0.0) as u32;
    rows.min(px_h - 1)
}

/// THE PICTURE, RAW (2026-11-17, Max: "two secs between I press the key
/// and the pill shows up… that is damn slow"): what `grim -t ppm` writes —
/// `P6`, its size, 255, then the pixels as they are — read as RGBA, with no
/// decoding to speak of. `None`: not a binary PPM of 8 bits a channel.
pub(crate) fn read_ppm(bytes: &[u8]) -> Option<image::RgbaImage> {
    if bytes.get(..2)? != b"P6" {
        return None;
    }
    let mut at = 2;
    let mut fields = [0u32; 3];
    for field in &mut fields {
        // (Space between them, and a comment from `#` to the line's end.)
        loop {
            while bytes.get(at)?.is_ascii_whitespace() {
                at += 1;
            }
            if *bytes.get(at)? != b'#' {
                break;
            }
            while *bytes.get(at)? != b'\n' {
                at += 1;
            }
        }
        let start = at;
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        *field = std::str::from_utf8(bytes.get(start..at)?)
            .ok()?
            .parse()
            .ok()?;
    }
    // (One space after the largest value, then the pixels.)
    if !bytes.get(at)?.is_ascii_whitespace() {
        return None;
    }
    at += 1;
    let [w, h, max] = fields;
    if max != 255 || w == 0 || h == 0 {
        return None;
    }
    let n = (w as usize).checked_mul(h as usize)?;
    let rgb = bytes.get(at..at.checked_add(n.checked_mul(3)?)?)?;
    let mut rgba = Vec::with_capacity(n * 4);
    for p in rgb.chunks_exact(3) {
        rgba.extend_from_slice(&[p[0], p[1], p[2], 255]);
    }
    image::RgbaImage::from_raw(w, h, rgba)
}

/// `(x, y, w, h)` of an RGBA picture `px` big, as RGB rows: what its PNG is
/// made from (a screen has no alpha to keep). `None`: not inside it.
fn rgb_part(rgba: &[u8], px: (u32, u32), (x, y, w, h): (u32, u32, u32, u32)) -> Option<Vec<u8>> {
    let (pw, ph) = (px.0 as usize, px.1 as usize);
    let (x, y, w, h) = (x as usize, y as usize, w as usize, h as usize);
    if w == 0 || h == 0 || x + w > pw || y + h > ph || rgba.len() < pw * ph * 4 {
        return None;
    }
    let mut rgb = Vec::with_capacity(w * h * 3);
    for row in y..y + h {
        let start = (row * pw + x) * 4;
        for p in rgba[start..start + w * 4].chunks_exact(4) {
            rgb.extend_from_slice(&p[..3]);
        }
    }
    Some(rgb)
}

/// RGB rows `w` × `h` as a PNG, QUICKLY: the fastest compression there is
/// (`fdeflate`) — a screen in a fraction of what the default takes, the
/// file somewhat bigger.
pub(crate) fn png_rgb(rgb: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Sub)
        .write_image(rgb, w, h, image::ExtendedColorType::Rgb8)
        .ok()?;
    Some(out)
}

/// `(x, y, w, h)` of an RGBA picture `px` big, as a PNG (quickly).
pub(crate) fn png_part(rgba: &[u8], px: (u32, u32), at: (u32, u32, u32, u32)) -> Option<Vec<u8>> {
    png_rgb(&rgb_part(rgba, px, at)?, at.2, at.3)
}

/// Where a picture is written before it takes `file`'s place: beside it
/// (the same folder: the rename is then one step), hidden, under its name.
pub(crate) fn part_beside(file: &Path) -> PathBuf {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    file.with_file_name(format!(".{name}.part"))
}

/// `bytes` in `file`'s place, whole or not at all.
fn replace(file: &Path, bytes: &[u8]) -> bool {
    let part = part_beside(file);
    let done = std::fs::write(&part, bytes).is_ok() && std::fs::rename(&part, file).is_ok();
    if !done {
        let _ = std::fs::remove_file(&part);
    }
    done
}

/// The screen as it was when the key went down.
pub(crate) struct Frame {
    /// Its pixels, as `grim` gave them raw.
    pixels: image::RgbaImage,
    /// The banner's strip to leave out of its top, in logical pixels (0:
    /// the banner stays — Controls → Screenshots → Banner).
    strip: i32,
    /// The screen it is of (its corner in the layout, its logical size), and
    /// the windows that were on it then, topmost first, on that screen.
    screen: Screen,
    wins: Vec<Area>,
}

/// A screenshot: what its preview, its file and the editor need of it. The
/// preview comes out as soon as the pixels are in (`prepare`); the PNG, the
/// clipboard and the file come right after, off the loop (`keep_shot`).
pub(crate) struct Kept {
    /// Its file, once it is written.
    file: OnceLock<PathBuf>,
    /// Thrown away (its ×) — before its file was there, perhaps: then the
    /// file is not kept either.
    dropped: AtomicBool,
    /// It went onto the clipboard.
    copied: AtomicBool,
    /// The owner keeps shots on the clipboard (Controls → Screenshots): a
    /// cut of it in the editor goes there too.
    pub clipboard: bool,
    /// The WHOLE screen as it was, RGBA (the editor's still, and what it
    /// cuts from), and its size; the file has `cut_top` rows fewer when the
    /// banner is left out.
    pub rgba: Vec<u8>,
    pub px: (u32, u32),
    pub cut_top: u32,
    pub screen: Screen,
    pub wins: Vec<Area>,
    /// The shot made small for the picture that hangs under its preview:
    /// its size and its pixels (RGBA)…
    small: (u32, u32, Vec<u8>),
    /// …and as a little file of its own, for the pill's thumbnail (the
    /// clipboard's thumbnailer reads files).
    thumb: PathBuf,
}

/// How long a cut saved in the editor waits for its shot's file (written
/// right after the preview came out).
const FILE_WITHIN: Duration = Duration::from_secs(15);

impl Kept {
    /// Its file, once it is written.
    pub(crate) fn file(&self) -> Option<&PathBuf> {
        self.file.get()
    }

    /// Its file, waited for up to `limit` (on a thread of its own).
    fn file_within(&self, limit: Duration) -> Option<PathBuf> {
        let until = Instant::now() + limit;
        loop {
            if let Some(file) = self.file.get() {
                return Some(file.clone());
            }
            if self.dropped.load(Ordering::Relaxed) || Instant::now() >= until {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.thumb);
    }
}

/// A shot whose key has not said yet what it is.
struct Pending {
    n: u64,
    /// When the key went down (the log says how long each step took).
    since: Instant,
    /// Controls → Screenshots → Print takes "Let me choose first": no shot;
    /// the release opens the live tool (a hold still records).
    choose: bool,
    /// The release came: it is the screenshot (as soon as it is here).
    keep: bool,
    /// What `grim` gave (`None` inside: nothing).
    frame: Option<Option<Frame>>,
}

/// A preview that is out on the card's long pill.
struct Preview {
    kept: Arc<Kept>,
    /// How much of its time is left, as of `looked` (`preview_left`).
    left: Duration,
    looked: Instant,
    n: u64,
}

/// What is left of a preview's time, `passed` after `left` was. Under the
/// hand its clock STANDS STILL — and it is owed `PREVIEW_AFTER_HAND` at the
/// least, so it never folds from under the hand nor the moment the hand
/// leaves; with no hand on it its time runs, on from where it stood.
pub(crate) fn preview_left(left: Duration, passed: Duration, hand: bool) -> Duration {
    if hand {
        left.max(PREVIEW_AFTER_HAND)
    } else {
        left.saturating_sub(passed)
    }
}

/// The key's and the screenshot's state (in `capture::Capture`).
#[derive(Default)]
pub(crate) struct Shots {
    press: Press,
    pending: Option<Pending>,
    preview: Option<Preview>,
    /// The shot the editor opens on, on its way through the tool's opening.
    pub(crate) opening: Option<Arc<Kept>>,
    /// Counts previews (a fold timer armed for one leaves the next alone).
    previews: u64,
    /// THE PICTURE under the preview: wanted (the pointer is on it), how far
    /// down it is (0 → 1), its clock, and whether its pixels are in the bar.
    hang: bool,
    hang_t: f32,
    hang_last: Option<Instant>,
    hang_pending: bool,
    hang_in: bool,
    /// A rig's pointer on the preview (`capture preview hover`).
    hover_forced: bool,
    /// The long pill is held shut: a picture is being taken.
    shut: bool,
}

/// How big the hanging picture is, for a shot `px` big on a bar `bar_w`
/// wide at scale `s`: `HANG_W` wide at the bar's scale, never more than
/// `HANG_SHARE` of the screen, as tall as the shot's own shape makes it.
pub(crate) fn hang_size(px: (u32, u32), bar_w: f32, s: f32) -> (f32, f32) {
    let w = (HANG_W * s).min(bar_w * HANG_SHARE).max(1.0).round();
    (w, (w * px.1 as f32 / px.0.max(1) as f32).round().max(1.0))
}

/// The screen `name` as `grim` gives it raw (a PPM in the session's own
/// folder, which is in memory), off the loop; the pointer in it or not.
fn grab_screen(name: &str, pointer: bool) -> Option<image::RgbaImage> {
    let tmp = crate::capture::scratch("ppm");
    let taken = crate::capture::grab(&Aim::Screen(name.to_owned()), pointer, &tmp);
    let pixels = if taken {
        std::fs::read(&tmp).ok().and_then(|raw| read_ppm(&raw))
    } else {
        None
    };
    let _ = std::fs::remove_file(&tmp);
    pixels
}

/// A screenshot, FIRST STEP (off the loop): what its preview needs and
/// nothing more — the banner's rows counted out, the shot made small (a box
/// filter: quick) for the picture that hangs under the pill, and that small
/// picture as a little file for the pill's own thumbnail.
fn prepare(frame: Frame, small_w: u32, clipboard: bool) -> Kept {
    let px = frame.pixels.dimensions();
    let cut_top = strip_px(frame.strip, frame.screen.h, px.1);
    let seen =
        image::imageops::crop_imm(&frame.pixels, 0, cut_top, px.0, px.1 - cut_top).to_image();
    let sw = small_w.clamp(1, px.0.max(1));
    let sh = ((u64::from(sw) * u64::from(seen.height())) / u64::from(px.0.max(1))).max(1) as u32;
    let small = image::imageops::thumbnail(&seen, sw, sh);
    let thumb = crate::capture::scratch("png");
    let written = png_part(small.as_raw(), (sw, sh), (0, 0, sw, sh))
        .is_some_and(|png| std::fs::write(&thumb, png).is_ok());
    if !written {
        warn!("capture: the preview's small picture was not written ({thumb:?})");
    }
    Kept {
        file: OnceLock::new(),
        dropped: AtomicBool::new(false),
        copied: AtomicBool::new(false),
        clipboard,
        rgba: frame.pixels.into_raw(),
        px,
        cut_top,
        screen: frame.screen,
        wins: frame.wins,
        small: (sw, sh, small.into_raw()),
        thumb,
    }
}

/// A screenshot, SECOND STEP (off the loop, the preview already out): the
/// shot — without the banner's strip when that is chosen — as a PNG, onto
/// the clipboard unless the owner keeps shots out of it, then its file in
/// Pictures → Screenshots. `None`: no file (it could not be written, or the
/// shot was thrown away meanwhile).
fn keep_shot(kept: &Kept) -> Option<PathBuf> {
    if kept.dropped.load(Ordering::Relaxed) {
        return None;
    }
    let (w, h) = kept.px;
    let png = png_part(&kept.rgba, kept.px, (0, kept.cut_top, w, h - kept.cut_top))?;
    let copied = kept.clipboard
        && !kept.dropped.load(Ordering::Relaxed)
        && crate::capture::copy("image/png", &png);
    kept.copied.store(copied, Ordering::Relaxed);
    let file = crate::capture::keep(&png, &crate::record::shots_folder(), SystemTime::now());
    info!(
        "capture: the screen {} → {file:?} (clipboard: {copied}, banner rows left out: {})",
        kept.screen.name, kept.cut_top
    );
    let file = file?;
    let _ = kept.file.set(file.clone());
    // (Thrown away while it was being written: it goes now.)
    if kept.dropped.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(&file);
        return None;
    }
    Some(file)
}

impl App {
    /// `capture press`: the key went down.
    pub(crate) fn capture_key_press(&mut self) {
        let now = Instant::now();
        match self
            .capture_tool
            .shots
            .press
            .press(now, self.recording.is_some())
        {
            None => {}
            Some(OnPress::StopRecording) => {
                let said = self.record_command("stop");
                info!("capture: the key stopped the recording ({said})");
            }
            Some(OnPress::Shoot) => {
                let n = self.capture_tool.shots.press.n;
                // ("Let me choose first": nothing is taken now; the release
                // opens the tool.)
                let choose = crate::shots_page::ShotChoice::now().choose_first;
                self.capture_tool.shots.pending = Some(Pending {
                    n,
                    since: now,
                    choose,
                    keep: false,
                    frame: None,
                });
                if !choose {
                    self.capture_shoot(n);
                }
                // (While the key is down, and only then: its sign, and the
                // moment it becomes a recording.)
                self.after_ms(SIGN_FROM.as_millis() as u64, move |app| {
                    app.capture_sign_frame(n)
                });
                self.after_ms(HOLD.as_millis() as u64, move |app| app.capture_held(n));
            }
        }
    }

    /// `capture release`: the key came up.
    pub(crate) fn capture_key_release(&mut self) {
        let keep = self.capture_tool.shots.press.release(Instant::now());
        self.capture_sign_off();
        if !keep {
            return;
        }
        if self
            .capture_tool
            .shots
            .pending
            .as_ref()
            .is_some_and(|p| p.choose)
        {
            self.capture_tool.shots.pending = None;
            self.capture_open();
            return;
        }
        if let Some(p) = self.capture_tool.shots.pending.as_mut() {
            p.keep = true;
        }
        self.capture_settle_if_ready();
    }

    /// Press `n` has been down `HOLD`: its shot is dropped and the screen is
    /// recorded.
    fn capture_held(&mut self, n: u64) {
        if !self.capture_tool.shots.press.held_enough(n, Instant::now()) {
            return;
        }
        self.capture_tool.shots.pending = None;
        self.capture_sign_off();
        let said = self.record_command("start");
        info!("capture: the key was held — {said}");
    }

    /// Take the screen the pointer is on, for press `n`: now, or once what
    /// of ours is on it (the tool, its pills, a preview) has been taken off.
    fn capture_shoot(&mut self, n: u64) {
        let mut ours = false;
        if self.capture_up() {
            self.capture_tool.tool = None;
            self.capture_pills_off_now();
            self.capture_changed();
            ours = true;
        }
        // (A preview that is out is settled as it is: its file stays. Its
        // pill and the picture hanging from it go in this same step.
        // The long pill stays shut until the picture is in: the pointer
        // resting where the preview was would bring the card's own hover
        // pill out in its place, into the picture.)
        self.capture_tool.shots.shut = true;
        if self.capture_preview_off_now() {
            ours = true;
        } else {
            self.capture_tool.shots.shut = false;
        }
        // (Dock off: drawn empty first, and back once the picture is in.)
        if self.capture_dock_away() {
            ours = true;
        }
        if ours {
            self.after_ms(HIDE_FIRST, move |app| app.capture_grab(n));
        } else {
            self.capture_grab(n);
        }
    }

    fn capture_grab(&mut self, n: u64) {
        let pointer = crate::hypr::cursor_pos();
        let monitors = crate::hypr::all_monitors();
        let under = pointer.and_then(|(x, y)| {
            monitors
                .iter()
                .find(|m| x >= m.x && x < m.x + m.w && y >= m.y && y < m.y + m.h)
                .cloned()
        });
        let Some(monitor) = under.or_else(|| crate::hypr::focused_monitor().ok()) else {
            warn!("capture: no screen to take");
            self.capture_grabbed(n, None);
            return;
        };
        let screen = Screen {
            name: monitor.name.clone(),
            x: monitor.x.round() as i32,
            y: monitor.y.round() as i32,
            w: monitor.w.round() as i32,
            h: monitor.h.round() as i32,
        };
        let bounds = (screen.w, screen.h);
        // (The windows as they stand NOW: the editor offers these.)
        let wins = crate::capture::stack(
            crate::hypr::client_geometries()
                .into_iter()
                .filter(|c| !c.special && c.workspace == monitor.active_ws)
                .filter_map(|c| {
                    let area = Area::new(
                        (c.x - monitor.x).round() as i32,
                        (c.y - monitor.y).round() as i32,
                        c.w.round() as i32,
                        c.h.round() as i32,
                    );
                    Some(Stacked {
                        area: area.clipped(bounds)?,
                        floating: c.floating,
                        fullscreen: c.fullscreen,
                        rank: c.focus_rank,
                    })
                })
                .collect(),
        );
        let name = screen.name.clone();
        let strip = self.capture_banner_cut(&name);
        let pointer = crate::shots_page::ShotChoice::now().pointer;
        let mut rest = Some((screen, wins));
        self.desktop_off_loop(
            move || grab_screen(&name, pointer),
            move |app, pixels| {
                let frame = pixels
                    .zip(rest.take())
                    .map(|(pixels, (screen, wins))| Frame {
                        pixels,
                        strip,
                        screen,
                        wins,
                    });
                app.capture_grabbed(n, frame);
            },
        );
    }

    /// `grim` answered for press `n`.
    fn capture_grabbed(&mut self, n: u64, frame: Option<Frame>) {
        // (The picture is in: the long pill is the pointer's again, and the
        // dock is back.)
        if std::mem::take(&mut self.capture_tool.shots.shut) {
            self.update_clip_reveal();
        }
        self.capture_dock_back();
        match self
            .capture_tool
            .shots
            .pending
            .as_mut()
            .filter(|p| p.n == n)
        {
            Some(p) => p.frame = Some(frame),
            // (Held into a recording meanwhile, or another press: dropped.)
            None => return,
        }
        self.capture_settle_if_ready();
    }

    /// The pending shot becomes the screenshot once both are true: the key
    /// said so, and the picture is here.
    fn capture_settle_if_ready(&mut self) {
        let shots = &mut self.capture_tool.shots;
        if !shots
            .pending
            .as_ref()
            .is_some_and(|p| p.keep && p.frame.is_some())
        {
            return;
        }
        let Some(Pending {
            frame: Some(frame),
            since,
            ..
        }) = shots.pending.take()
        else {
            return;
        };
        info!(
            "capture: the screen's pixels are in {} ms after the key",
            since.elapsed().as_millis()
        );
        let Some(frame) = frame else {
            crate::capture::notify(tr("The screenshot could not be taken"), "", None);
            return;
        };
        let mut frame = Some(frame);
        // (The hanging picture's width in the bar's own pixels.)
        let (bar_w, s) = (self.options_size.0 as f32, self.options_scale());
        let small_w = (hang_size((16, 9), bar_w, s).0
            * self.surface_scale(crate::fractional::SurfaceKind::Options))
        .round()
        .max(1.0) as u32;
        let choice = crate::shots_page::ShotChoice::now();
        // FIRST what the hand waits for — the preview —, THEN the PNG, the
        // clipboard and the file (the slow part), each off the loop.
        self.desktop_off_loop(
            move || frame.take().map(|f| prepare(f, small_w, choice.clipboard)),
            move |app, kept| {
                let Some(kept) = kept else {
                    return;
                };
                let kept = Arc::new(kept);
                if choice.preview {
                    app.capture_preview_show(kept.clone());
                    info!(
                        "capture: the preview is out {} ms after the key",
                        since.elapsed().as_millis()
                    );
                }
                let mut job = Some(kept.clone());
                app.desktop_off_loop(
                    move || job.take().and_then(|k| keep_shot(&k)),
                    move |_app, file| {
                        info!(
                            "capture: the shot is kept {} ms after the key",
                            since.elapsed().as_millis()
                        );
                        match file {
                            // (No preview: the shot says itself, as the
                            // tool's do — a shot is never silent.)
                            Some(file) if !choice.preview => {
                                let place = crate::capture::shown(&crate::record::shots_folder());
                                let body = if kept.copied.load(Ordering::Relaxed) {
                                    fill(tr("It is in {0} and on the clipboard."), &[("0", &place)])
                                } else {
                                    fill(tr("It is in {0}."), &[("0", &place)])
                                };
                                crate::capture::notify(tr("Screenshot saved"), &body, Some(&file));
                            }
                            Some(_) => {}
                            None if kept.dropped.load(Ordering::Relaxed) => {}
                            None => crate::capture::notify(
                                tr("The screenshot could not be saved"),
                                "",
                                None,
                            ),
                        }
                    },
                );
            },
        );
    }

    /// THE PREVIEW out of the card's pill, for `PREVIEW_FOR`.
    fn capture_preview_show(&mut self, kept: Arc<Kept>) {
        let shots = &mut self.capture_tool.shots;
        shots.previews += 1;
        let n = shots.previews;
        self.clip_thumb_ask(&kept.thumb.to_string_lossy());
        // (Its bigger picture into the bar's one big picture, for the hover.)
        if let Some(renderer) = self.options_renderer.as_mut() {
            renderer.set_video_frame(kept.small.0, kept.small.1, &kept.small.2);
            self.capture_tool.shots.hang_in = true;
        }
        self.capture_tool.shots.preview = Some(Preview {
            kept,
            left: PREVIEW_FOR,
            looked: Instant::now(),
            n,
        });
        self.clip_long_show(true, false);
        self.capture_preview_look(n);
    }

    /// A preview that is out looks whether to fold: when its time is spent,
    /// and its time does not run under the pointer.
    fn capture_preview_look(&mut self, n: u64) {
        self.after_ms(PREVIEW_LOOK, move |app| {
            let hand = app.capture_preview_hand();
            app.capture_hang_sync();
            let Some(p) = app.capture_tool.shots.preview.as_mut().filter(|p| p.n == n) else {
                return;
            };
            let now = Instant::now();
            p.left = preview_left(p.left, now.duration_since(p.looked), hand);
            p.looked = now;
            if p.left.is_zero() {
                app.capture_tool.shots.preview = None;
                app.capture_hang_sync();
                app.clip_long_show(false, false);
            } else {
                app.capture_preview_look(n);
            }
        });
    }

    /// Whether the card's long pill is held shut (a picture is being taken).
    pub(crate) fn capture_long_shut(&self) -> bool {
        self.capture_tool.shots.shut
    }

    /// Whether a preview is out.
    pub(crate) fn capture_preview_out(&self) -> bool {
        self.capture_tool.shots.preview.is_some()
    }

    /// Whether the card's long pill is the capture's now (a preview, or the
    /// held key's sign): the card's own hover leaves it alone meanwhile.
    pub(crate) fn capture_long_out(&self) -> bool {
        self.capture_preview_out() || self.capture_tool.shots.press.sign(Instant::now()).is_some()
    }

    /// The preview's ×: the shot is thrown away.
    pub(crate) fn capture_preview_close(&mut self) -> bool {
        let Some(p) = self.capture_tool.shots.preview.take() else {
            return false;
        };
        // (Its file may not be there yet: then it goes as it lands.)
        p.kept.dropped.store(true, Ordering::Relaxed);
        let gone = p
            .kept
            .file()
            .is_some_and(|f| std::fs::remove_file(f).is_ok());
        info!(
            "capture: the screenshot {:?} thrown away ({gone})",
            p.kept.file()
        );
        self.capture_hang_sync();
        self.clip_long_show(false, false);
        self.draw_options();
        true
    }

    /// A click on the preview (`capture edit`): THE EDITOR over the shot.
    pub(crate) fn capture_edit(&mut self) -> bool {
        let Some(p) = self.capture_tool.shots.preview.take() else {
            return false;
        };
        self.capture_hang_sync();
        self.clip_long_show(false, false);
        if self.capture_up() {
            self.capture_close();
        }
        let name = p.kept.screen.name.clone();
        self.capture_tool.shots.opening = Some(p.kept);
        if !self.capture_follow(&name) {
            self.capture_open_on(&name);
        }
        true
    }

    /// A click on the card's long pill while a preview is on it: its × (the
    /// pill's last stretch) throws the shot away, the rest opens the editor.
    pub(crate) fn capture_preview_clicked(&mut self) {
        // (The × is on the pill's row only: the picture hanging under it is
        // the pill's, all of it.)
        let (r, ph) = (self.clip_rect(), self.options_pill_h());
        let on_close = self
            .options_ptr
            .is_some_and(|(x, y)| x >= r.x + r.w - ph * 1.2 && y <= r.y + ph);
        if on_close {
            self.capture_preview_close();
        } else {
            self.capture_edit();
        }
    }

    /// The held key's sign: frames while it shows, the long pill out for it.
    fn capture_sign_frame(&mut self, n: u64) {
        let press = self.capture_tool.shots.press;
        if press.n != n || press.sign(Instant::now()).is_none() {
            return;
        }
        self.clip_long_show(true, false);
        self.draw_options();
        self.after_ms(SIGN_FRAME, move |app| app.capture_sign_frame(n));
    }

    /// The key is up (or became a recording): its sign goes.
    fn capture_sign_off(&mut self) {
        if !self.capture_preview_out() {
            self.clip_long_show(false, false);
        }
        self.draw_options();
    }

    /// Whether the hand is on the preview: the pointer on the card's pill,
    /// its long pill or the picture hanging from it (one rect), or a rig's.
    fn capture_preview_hand(&self) -> bool {
        self.capture_tool.shots.hover_forced
            || matches!(
                self.options_hover,
                Some(PillId::Clipboard | PillId::ClipboardBox)
            )
    }

    /// `capture preview hover|unhover`: a rig's pointer on the preview.
    pub(crate) fn capture_preview_hover(&mut self, on: bool) {
        self.capture_tool.shots.hover_forced = on && self.capture_preview_out();
        self.capture_hang_sync();
    }

    /// The picture hangs while the hand is on a preview that is out, and
    /// folds when either ends (eased; its clock runs only while it moves).
    pub(crate) fn capture_hang_sync(&mut self) {
        if !self.capture_preview_out() {
            self.capture_tool.shots.hover_forced = false;
        }
        let want = self.capture_preview_out() && self.capture_preview_hand();
        let shots = &mut self.capture_tool.shots;
        if shots.hang != want || (shots.hang_t > 0.0 && !want) {
            shots.hang = want;
            self.schedule_tick(
                |a| {
                    (
                        &mut a.capture_tool.shots.hang_pending,
                        &mut a.capture_tool.shots.hang_last,
                    )
                },
                App::tick_capture_hang,
            );
        }
    }

    fn tick_capture_hang(&mut self) {
        let now = Instant::now();
        let shots = &mut self.capture_tool.shots;
        let dt = shots
            .hang_last
            .map_or(0.0, |l| now.duration_since(l).as_secs_f32().min(0.05));
        shots.hang_last = Some(now);
        let (t, moving) = crate::animation::ease_toward(
            shots.hang_t,
            f32::from(u8::from(shots.hang)),
            dt,
            crate::animation::MORPH_RATE,
            crate::animation::settle_t(HANG_W * 0.6),
        );
        shots.hang_t = t;
        self.sync_options_input();
        self.draw_options();
        if moving {
            self.schedule_tick(
                |a| {
                    (
                        &mut a.capture_tool.shots.hang_pending,
                        &mut a.capture_tool.shots.hang_last,
                    )
                },
                App::tick_capture_hang,
            );
        } else {
            self.capture_tool.shots.hang_last = None;
            self.capture_hang_let_go();
        }
    }

    /// The bar's big picture is given back once nothing shows it.
    fn capture_hang_let_go(&mut self) {
        let shots = &mut self.capture_tool.shots;
        if shots.preview.is_none() && shots.hang_t <= 0.0 && std::mem::take(&mut shots.hang_in) {
            if let Some(renderer) = self.options_renderer.as_mut() {
                renderer.drop_video();
            }
        }
    }

    /// The preview AND the picture hanging from it off the banner NOW, in
    /// one step and with no easing (a picture is about to be taken, or the
    /// live tool opens); the shot stays as it was saved. Whether anything of
    /// them was out.
    pub(crate) fn capture_preview_off_now(&mut self) -> bool {
        let shots = &mut self.capture_tool.shots;
        let was = shots.preview.take().is_some() || shots.hang_t > 0.0;
        if !was {
            return false;
        }
        (shots.hang, shots.hang_t, shots.hover_forced) = (false, 0.0, false);
        self.capture_hang_let_go();
        self.clip_long_show(false, true);
        self.sync_options_input();
        self.draw_options();
        true
    }

    /// How far down the picture hangs (0: not at all).
    pub(crate) fn capture_hang_t(&self) -> f32 {
        self.capture_tool.shots.hang_t
    }

    /// The hanging picture's size on the bar (`None`: no preview is out).
    fn capture_hang_size(&self) -> Option<(f32, f32)> {
        let p = self.capture_tool.shots.preview.as_ref()?;
        Some(hang_size(
            p.kept.px,
            self.options_size.0 as f32,
            self.options_scale(),
        ))
    }

    /// How much taller than its pill the long pill is for the picture, when
    /// it hangs whole (`capture_hang_extra`: now).
    pub(crate) fn capture_hang_full(&self) -> f32 {
        self.capture_hang_size()
            .map_or(0.0, |(_, h)| h + 2.0 * HANG_PAD * self.options_scale())
    }

    pub(crate) fn capture_hang_extra(&self) -> f32 {
        self.capture_hang_t().clamp(0.0, 1.0) * self.capture_hang_full()
    }

    /// The key's and the preview's state, for the state line.
    pub(crate) fn capture_shot_state(&self) -> String {
        let s = &self.capture_tool.shots;
        let preview = s.preview.as_ref().map_or_else(
            || "none".to_owned(),
            |p| {
                format!(
                    "out {:?} {}x{}",
                    p.kept.file().and_then(|f| f.file_name()).map_or_else(
                        || "(being written)".to_owned(),
                        |n| n.to_string_lossy().into_owned()
                    ),
                    p.kept.px.0,
                    p.kept.px.1
                )
            },
        );
        let picture = if s.hang {
            "hangs"
        } else if s.hang_t > 0.0 {
            "folding"
        } else {
            "folded"
        };
        format!(
            "key {} preview {preview} picture {picture}",
            if s.press.is_down() { "down" } else { "up" }
        )
    }

    /// SAVE in the editor: `area` of the still cut out, written over the
    /// shot's file and put on the clipboard in the whole one's place — off
    /// the loop. (The whole screen: nothing to do, the shot stays.)
    pub(crate) fn capture_still_save(&mut self, kept: Arc<Kept>, area: Area) {
        let (x, y, w, h) = crop_px(area, (kept.screen.w, kept.screen.h), kept.px);
        // (Banner off: nothing of its strip, wherever the region reached.)
        let top = y.max(kept.cut_top);
        let at = (
            x,
            top,
            w,
            (y + h)
                .saturating_sub(top)
                .max(1)
                .min(kept.px.1.saturating_sub(top).max(1)),
        );
        let spawned = std::thread::Builder::new()
            .name("capture-cut".into())
            .spawn(move || {
                let done = png_part(&kept.rgba, kept.px, at).is_some_and(|part| {
                    // (The shot's own file is written right after its
                    // preview came out: a quick hand can be here first.)
                    let Some(file) = kept.file_within(FILE_WITHIN) else {
                        return false;
                    };
                    let copied = kept.clipboard && crate::capture::copy("image/png", &part);
                    let written = replace(&file, &part);
                    info!("capture: {file:?} cut to {at:?} (file: {written}, clipboard: {copied})");
                    written
                });
                if !done {
                    crate::capture::notify(tr("The screenshot could not be saved"), "", None);
                }
            });
        if let Err(e) = spawned {
            warn!("capture: cannot cut the screenshot ({e})");
        }
    }

    /// COPY TEXT in the editor: the words in `area` of the still.
    pub(crate) fn capture_still_text(&mut self, kept: Arc<Kept>, area: Area) {
        let at = crop_px(area, (kept.screen.w, kept.screen.h), kept.px);
        let spawned = std::thread::Builder::new()
            .name("capture-read".into())
            .spawn(move || {
                let tmp = crate::capture::scratch("png");
                let written = png_part(&kept.rgba, kept.px, at)
                    .is_some_and(|part| std::fs::write(&tmp, part).is_ok());
                if written {
                    crate::capture::read_picture(&tmp, &format!("{at:?} of {:?}", kept.file()));
                } else {
                    crate::capture::notify(tr("The text could not be read"), "", None);
                }
                let _ = std::fs::remove_file(&tmp);
            });
        if let Err(e) = spawned {
            warn!("capture: cannot read the screenshot ({e})");
        }
    }

    /// THE CARD'S LONG PILL as the capture's (`push_clip_pill` asks first):
    /// the preview — its small picture, `Screenshot`, a × — or the held
    /// key's sign, filling. False: it is the card's own.
    pub(crate) fn push_capture_long(
        &self,
        scene: &mut Scene,
        rect: Rect,
        ink: [f32; 4],
        a: f32,
    ) -> bool {
        let shots = &self.capture_tool.shots;
        let sign = shots.press.sign(Instant::now());
        if shots.preview.is_none() && sign.is_none() {
            return false;
        }
        if a <= 0.01 {
            return true;
        }
        let s = self.options_scale();
        // (The pill's own row: under it, the picture that hangs on hover.)
        let ph = self.options_pill_h().min(rect.h);
        let hang = shots.hang_t.clamp(0.0, 1.0);
        if let (Some((pw, pic_h)), true) = (self.capture_hang_size(), hang > 0.01 && shots.hang_in)
        {
            let at = Rect::new(
                (rect.x + (rect.w - pw) / 2.0).round(),
                (rect.y + ph + HANG_PAD * s).round(),
                pw,
                pic_h,
            );
            // (Cut by the box as it grows: the picture is uncovered, not moved.)
            scene.video = Some((
                scene.grids.len(),
                IconInst {
                    rect: at,
                    layer: 0,
                    tint: [at.x, at.y, at.x + at.w, at.y + at.h],
                    ring: -1.6,
                    plate: [
                        HANG_CORNER * s,
                        a * ((hang - 0.2) / 0.6).clamp(0.0, 1.0),
                        0.0,
                        0.0,
                    ],
                },
            ));
            scene.grids.push(crate::content::GridContent {
                clip: rect,
                ..Default::default()
            });
        }
        let ty = rect.y + (ph - LINE_PX * s) / 2.0;
        let word = |text: &str,
                    x: f32,
                    max_w: f32,
                    family: Option<&'static str>,
                    k: f32,
                    centered: bool| Label {
            text: text.to_owned(),
            pos: (x, ty),
            max_w,
            font_px: FONT_PX * s,
            line_px: LINE_PX * s,
            centered,
            dim: false,
            cache: true,
            family,
            color: Some([ink[0], ink[1], ink[2], ink[3] * a * k]),
            clip: Some(rect),
        };
        let lead = Rect::new(rect.x + PILL_PAD_X * s * 0.6, rect.y, ph, ph);
        let tx = lead.x + lead.w + PILL_PAD_X * s * 0.5;
        // THE HELD KEY: the pill fills as the task pill does, and says what
        // comes when it is full.
        if let Some(fill) = sign {
            let cap = ph / 2.0;
            let fw = (rect.w * fill).max(2.0 * cap).min(rect.w);
            scene.rects.push(RectInst {
                rect: Rect::new(rect.x, rect.y, fw, ph),
                radius: cap,
                color: [ink[0], ink[1], ink[2], 0.14 * a],
                glass: 0.0,
                border: 0.0,
            });
            scene.labels.push(word(
                GLYPH_FILM,
                lead.x + lead.w / 2.0,
                lead.w + 4.0,
                Some(NERD),
                1.0,
                true,
            ));
            scene.labels.push(word(
                tr("Keep holding to record the screen"),
                tx,
                (rect.x + rect.w - PILL_PAD_X * s - tx).max(0.0),
                None,
                1.0,
                false,
            ));
            return true;
        }
        let Some(p) = shots.preview.as_ref() else {
            return true;
        };
        // THE PREVIEW: the shot small (the camera until its picture is in),
        // its word, and a × at the pill's end.
        match self.clip_thumb_of(&p.kept.thumb.to_string_lossy()) {
            Some(layer) => {
                let side = ph - 4.0 * s;
                let tile = Rect::new(
                    lead.x + (lead.w - side) / 2.0,
                    rect.y + (ph - side) / 2.0,
                    side,
                    side,
                );
                scene.icons.push(IconInst {
                    rect: tile,
                    layer,
                    tint: [0.0; 4],
                    ring: -1.0,
                    plate: crate::content::NO_PLATE,
                });
                scene.icon_fade.push(a);
            }
            None => scene.labels.push(word(
                GLYPH_SHOT,
                lead.x + lead.w / 2.0,
                lead.w + 4.0,
                Some(NERD),
                1.0,
                true,
            )),
        }
        let close = Rect::new(rect.x + rect.w - ph, rect.y, ph, ph);
        scene.labels.push(word(
            tr("Screenshot"),
            tx,
            (close.x - tx).max(0.0),
            None,
            1.0,
            false,
        ));
        let over_close = self.options_hover == Some(PillId::ClipboardBox)
            && self
                .options_ptr
                .is_some_and(|(x, y)| x >= rect.x + rect.w - ph * 1.2 && y <= rect.y + ph);
        scene.labels.push(word(
            "×",
            close.x + close.w / 2.0,
            close.w + 4.0,
            None,
            if over_close { 1.0 } else { 0.55 },
            true,
        ));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_hanging_picture_is_360_wide_at_the_bars_scale_a_third_of_the_screen_at_most_and_the_shots_shape(
    ) {
        assert_eq!(hang_size((1440, 900), 1440.0, 1.0), (360.0, 225.0));
        // A bigger bar: bigger with it.
        assert_eq!(hang_size((2880, 1800), 1920.0, 1.5), (540.0, 338.0));
        // A narrow screen: a third of it, no more.
        assert_eq!(hang_size((1024, 768), 900.0, 1.0), (300.0, 225.0));
        // A screen turned on its side keeps its shape.
        let (w, h) = hang_size((1080, 1920), 1080.0, 1.0);
        assert_eq!((w, h), (360.0, 640.0));
    }

    #[test]
    fn a_previews_time_stands_still_under_the_hand_and_goes_on_when_it_leaves() {
        let look = ms(250);
        // Alone: its four seconds, then gone.
        let (mut left, mut looks) = (PREVIEW_FOR, 0);
        while !left.is_zero() {
            left = preview_left(left, look, false);
            looks += 1;
        }
        assert_eq!(looks, 16);
        // The hand comes after one second and stays ten: nothing is spent
        // meanwhile, and what was left is left when it goes.
        let mut left = PREVIEW_FOR;
        for _ in 0..4 {
            left = preview_left(left, look, false);
        }
        assert_eq!(left, ms(3000));
        for _ in 0..40 {
            left = preview_left(left, look, true);
        }
        assert_eq!(left, ms(3000), "its own time goes on from where it stood");
        left = preview_left(left, look, false);
        assert_eq!(left, ms(2750));
        // The hand comes at the very end: it is not folded from under the
        // hand, nor the moment the hand leaves.
        let left = preview_left(ms(100), look, true);
        assert_eq!(left, PREVIEW_AFTER_HAND);
        assert!(!preview_left(left, look, false).is_zero());
    }

    #[test]
    fn a_tap_is_a_screenshot() {
        let t0 = Instant::now();
        let mut key = Press::default();
        assert_eq!(key.press(t0, false), Some(OnPress::Shoot));
        // (A tap shows no sign.)
        assert_eq!(key.sign(t0 + ms(120)), None);
        assert!(
            key.release(t0 + ms(120)),
            "the shot taken at the press is the screenshot"
        );
        // Its hold timer, firing later, finds the key up.
        assert!(!key.held_enough(key.n, t0 + HOLD));
        assert!(!key.is_down());
    }

    #[test]
    fn a_hold_becomes_a_recording_and_its_release_is_nothing() {
        let t0 = Instant::now();
        let mut key = Press::default();
        assert_eq!(key.press(t0, false), Some(OnPress::Shoot));
        let n = key.n;
        // The sign: from 300 ms, growing to whole at 1.5 s.
        assert_eq!(key.sign(t0 + ms(299)), None);
        assert_eq!(key.sign(t0 + SIGN_FROM), Some(0.0));
        let half = key.sign(t0 + ms(900)).unwrap();
        assert!((half - 0.5).abs() < 0.01, "{half}");
        assert_eq!(key.sign(t0 + HOLD), Some(1.0));
        // Not yet at 1.4 s; at 1.5 s, once.
        assert!(!key.held_enough(n, t0 + ms(1400)));
        assert!(key.held_enough(n, t0 + HOLD));
        assert!(!key.held_enough(n, t0 + HOLD + ms(10)), "said once");
        assert_eq!(key.sign(t0 + HOLD + ms(10)), None, "the sign goes with it");
        assert!(
            !key.release(t0 + ms(2100)),
            "the release after it does nothing"
        );
    }

    #[test]
    fn a_release_just_before_the_hold_is_still_a_screenshot_and_one_after_is_not() {
        let t0 = Instant::now();
        let mut key = Press::default();
        key.press(t0, false);
        assert!(key.release(t0 + ms(1499)));
        // A hold whose timer was late: the release itself says it was held.
        key.press(t0 + ms(5000), false);
        assert!(!key.release(t0 + ms(5000) + HOLD));
    }

    #[test]
    fn a_press_while_recording_stops_it_and_shoots_nothing() {
        let t0 = Instant::now();
        let mut key = Press::default();
        assert_eq!(key.press(t0, true), Some(OnPress::StopRecording));
        assert_eq!(key.sign(t0 + ms(800)), None);
        assert!(
            !key.held_enough(key.n, t0 + HOLD),
            "never a new recording out of the press that stopped one"
        );
        assert!(!key.release(t0 + ms(2000)));
        // The next press is an ordinary one.
        assert_eq!(key.press(t0 + ms(3000), false), Some(OnPress::Shoot));
    }

    #[test]
    fn a_repeat_of_a_key_that_is_down_is_not_a_press_and_an_old_timer_is_not_this_press() {
        let t0 = Instant::now();
        let mut key = Press::default();
        key.press(t0, false);
        let first = key.n;
        assert_eq!(key.press(t0 + ms(40), false), None);
        assert!(key.release(t0 + ms(100)));
        assert!(!key.release(t0 + ms(110)), "a release with no press");
        // A second press: the first one's timer does not make it a recording.
        key.press(t0 + ms(1000), false);
        assert!(!key.held_enough(first, t0 + ms(1000) + HOLD));
        assert!(key.held_enough(key.n, t0 + ms(1000) + HOLD));
    }

    #[test]
    fn a_region_is_cut_in_the_pictures_own_pixels() {
        // Scale 1: as it is.
        assert_eq!(
            crop_px(Area::new(300, 100, 640, 400), (1440, 900), (1440, 900)),
            (300, 100, 640, 400)
        );
        // Scale 2.
        assert_eq!(
            crop_px(Area::new(300, 100, 640, 400), (1440, 900), (2880, 1800)),
            (600, 200, 1280, 800)
        );
        // Scale 1.6 (a 2560×1600 panel shown as 1600×1000).
        assert_eq!(
            crop_px(Area::new(10, 15, 101, 33), (1600, 1000), (2560, 1600)),
            (16, 24, 162, 53)
        );
        // Scale 0.75 (a 1440×900 panel shown as 1920×1200): each edge rounded.
        assert_eq!(
            crop_px(Area::new(10, 10, 101, 51), (1920, 1200), (1440, 900)),
            (8, 8, 75, 38)
        );
        // The whole screen is the whole picture, at any scale.
        assert_eq!(
            crop_px(Area::new(0, 0, 1920, 1200), (1920, 1200), (1440, 900)),
            (0, 0, 1440, 900)
        );
        assert_eq!(
            crop_px(Area::new(0, 0, 1600, 1000), (1600, 1000), (2560, 1600)),
            (0, 0, 2560, 1600)
        );
    }

    #[test]
    fn two_regions_that_meet_on_the_screen_meet_in_the_picture() {
        for (logical, px) in [
            ((1920, 1200), (1440, 900)),
            ((1600, 1000), (2560, 1600)),
            ((1440, 900), (1440, 900)),
        ] {
            for split in [1, 7, 333, 801, 1001] {
                let left = crop_px(Area::new(0, 0, split, 100), logical, px);
                let right = crop_px(Area::new(split, 0, logical.0 - split, 100), logical, px);
                assert_eq!(left.0 + left.2, right.0, "{logical:?} {px:?} {split}");
                assert_eq!(right.0 + right.2, px.0);
            }
        }
    }

    #[test]
    fn a_cut_never_leaves_the_picture_and_is_never_empty() {
        let px = (1440, 900);
        let (x, y, w, h) = crop_px(Area::new(1430, 890, 500, 500), (1440, 900), px);
        assert_eq!((x + w, y + h), px);
        let (_, _, w, h) = crop_px(Area::new(5, 5, 1, 1), (1920, 1200), px);
        assert!(w >= 1 && h >= 1);
        let (x, y, w, h) = crop_px(Area::new(1920, 1200, 10, 10), (1920, 1200), px);
        assert!(x < px.0 && y < px.1 && x + w <= px.0 && y + h <= px.1 && w >= 1 && h >= 1);
    }

    #[test]
    fn the_cut_takes_the_whole_files_place_under_its_own_name() {
        let file = Path::new("/home/u/Pictures/Screenshots/Screenshot 2026-11-16 22-03-21.png");
        let part = part_beside(file);
        assert_eq!(
            part,
            Path::new("/home/u/Pictures/Screenshots/.Screenshot 2026-11-16 22-03-21.png.part")
        );
        assert_eq!(
            part.parent(),
            file.parent(),
            "beside it: the rename is one step"
        );
        // On the disk: the picture is cut, and its file is the cut one after.
        let dir = std::env::temp_dir().join(format!("wr-capture-cut-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let whole =
            image::RgbaImage::from_fn(40, 30, |x, y| image::Rgba([x as u8, y as u8, 7, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        whole.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let file = dir.join("Screenshot.png");
        std::fs::write(&file, png.get_ref()).unwrap();
        let part = png_part(whole.as_raw(), (40, 30), (10, 5, 20, 12)).expect("cut");
        assert!(replace(&file, &part));
        let after = image::open(&file).unwrap().to_rgba8();
        assert_eq!((after.width(), after.height()), (20, 12));
        assert_eq!(
            after.get_pixel(0, 0).0,
            [10, 5, 7, 255],
            "from where the region began"
        );
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            1,
            "nothing left beside it"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_banners_strip_is_cut_in_the_pictures_own_rows_at_any_scale() {
        // A 28-pixel banner on a screen 900 tall, shot at its own size.
        assert_eq!(strip_px(28, 900, 900), 28);
        // The MacBook at 0.75: 1200 logical rows are 900 of the picture.
        assert_eq!(strip_px(28, 1200, 900), 21);
        // 1.6: 44.8 rows — the row the banner's edge passes through is its.
        assert_eq!(strip_px(28, 1200, 1920), 45);
        assert_eq!(strip_px(28, 1080, 2160), 56, "scale 2");
        // Nothing to cut, or nothing it could be cut from.
        assert_eq!(strip_px(0, 900, 900), 0);
        assert_eq!(strip_px(28, 0, 900), 0);
        assert_eq!(strip_px(28, 900, 0), 0);
        // Never the whole picture.
        assert_eq!(strip_px(5000, 900, 900), 899);
    }

    #[test]
    fn a_picture_without_the_banner_begins_under_it() {
        let whole =
            image::RgbaImage::from_fn(40, 30, |x, y| image::Rgba([x as u8, y as u8, 7, 255]));
        // A strip of 4 logical rows on a screen 20 tall shot at 30 rows: 6.
        let rows = strip_px(4, 20, 30);
        assert_eq!(rows, 6);
        let png = png_part(whole.as_raw(), (40, 30), (0, rows, 40, 30 - rows)).unwrap();
        let after = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!((after.width(), after.height()), (40, 24));
        assert_eq!(
            after.get_pixel(3, 0).0,
            [3, 6, 7, 255],
            "its first row is the screen's under the strip"
        );
        // The whole of it, every pixel as it was (no alpha is lost: a
        // screen has none).
        let all =
            image::load_from_memory(&png_part(whole.as_raw(), (40, 30), (0, 0, 40, 30)).unwrap())
                .unwrap()
                .to_rgba8();
        assert_eq!(all, whole);
        // Outside the picture: nothing.
        assert_eq!(png_part(whole.as_raw(), (40, 30), (30, 0, 20, 5)), None);
        assert_eq!(png_part(whole.as_raw(), (40, 30), (0, 0, 0, 5)), None);
    }

    #[test]
    fn grims_raw_picture_is_read_as_it_is() {
        // A 3 × 2 PPM with a comment where its header allows one.
        let mut raw = b"P6\n# grim\n3 2\n255\n".to_vec();
        raw.extend((0..18u8).map(|v| v * 10));
        let pic = read_ppm(&raw).expect("a PPM");
        assert_eq!(pic.dimensions(), (3, 2));
        assert_eq!(pic.get_pixel(0, 0).0, [0, 10, 20, 255]);
        assert_eq!(pic.get_pixel(2, 1).0, [150, 160, 170, 255]);
        // What is not one: another kind, 16 bits a channel, too short, no size.
        let mut grey = raw.clone();
        grey[1] = b'5';
        assert!(read_ppm(&grey).is_none());
        assert!(read_ppm(b"P6\n3 2\n65535\n\0\0").is_none());
        assert!(read_ppm(&raw[..raw.len() - 1]).is_none());
        assert!(read_ppm(b"P6\n\n").is_none());
        assert!(read_ppm(b"").is_none());
    }

    #[test]
    fn a_shot_thrown_away_before_its_file_landed_leaves_no_file() {
        let dir = std::env::temp_dir().join(format!("wr-capture-drop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let kept = Kept {
            file: OnceLock::new(),
            dropped: AtomicBool::new(false),
            copied: AtomicBool::new(false),
            clipboard: false,
            rgba: vec![9; 4 * 4 * 4],
            px: (4, 4),
            cut_top: 0,
            screen: Screen {
                name: "T".into(),
                x: 0,
                y: 0,
                w: 4,
                h: 4,
            },
            wins: Vec::new(),
            small: (1, 1, vec![0; 4]),
            thumb: dir.join("thumb.png"),
        };
        assert!(kept.file().is_none() && kept.file_within(Duration::ZERO).is_none());
        // The × came first: its file is not kept, and waiting for it ends.
        kept.dropped.store(true, Ordering::Relaxed);
        assert!(kept.file_within(Duration::from_secs(5)).is_none());
        std::fs::write(&kept.thumb, b"x").unwrap();
        drop(kept);
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            0,
            "its little picture goes with it"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

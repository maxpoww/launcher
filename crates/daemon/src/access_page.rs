//! ACCESSIBILITY (Max, 2026-11-06, the Controls gap audit: every settings
//! app has a page for it and Golem had none): Controls → ACCESSIBILITY —
//! bigger text, the pointer's size, the screen magnified round the
//! pointer, less motion, and a screen reader.
//!
//! TEXT SIZE is one factor the apps and the shell share: dconf's
//! `text-scaling-factor` (GTK reads it live, Qt through the portal) and the
//! shell's own zooms (`zoom.rs`: the bar, the menus, the file windows, the
//! quick card, the desktop) set to the same number on the UI thread
//! (`App::control_pick`, key `access-text`). THE MAGNIFIER is the
//! compositor's zoom about the pointer (`cursor.zoom_factor`), kept as the
//! input choices are. LESS MOTION is the shell's own flag
//! (`animation::reduce_motion`: every animation snaps), the compositor's
//! animations off (`settings.lua` turns the leaves off too, as the stage
//! does; turned back on, the config is reloaded, which restores every
//! leaf's own curve), and dconf's `enable-animations` for the apps. THE
//! SCREEN READER is Orca: on this machine, a switch that runs it; absent,
//! installed as any app is (the dock's own install). REDUCE TRANSPARENCY and
//! INCREASE CONTRAST are THE STANDARD's (2026-12-05, `tokens.rs`): kept as
//! Reduce motion is, set at start (`controls::reassert` → [`assert_saved`])
//! and at a pick (`App::control_pick`), every surface drawn again.

/// THE STANDARD's switches as saved, onto the tokens: Reduce transparency,
/// Increase contrast, and Tiles' "Dim windows out of focus" (D10).
pub(crate) fn assert_saved(s: &GolemSettings) {
    crate::tokens::set_reduce_transparency(s.reduce_transparency == Some(true));
    crate::tokens::set_increase_contrast(s.increase_contrast == Some(true));
    crate::tokens::set_dim_unfocused(s.dim_unfocused == Some(true));
}

use crate::controls::{choice_of, group_of, line_of, on_off_of, ControlView, Group};
use crate::display::GolemSettings;
use crate::i18n::tr;

/// Text sizes: the factor every surface and app is scaled by.
const TEXT_SIZES: [(f64, &str); 4] = [(1.0, "Normal"), (1.15, "Large"), (1.3, "Larger"), (1.5, "Largest")];

/// The magnifier's steps (1 = off).
const MAGNIFIERS: [(f64, &str); 4] = [(1.0, "Off"), (1.5, "1.5×"), (2.0, "2×"), (3.0, "3×")];

/// Orca, as nixpkgs and its desktop file name it.
pub(crate) const READER_ATTR: &str = "orca";
pub(crate) const READER_ID: &str = "org.gnome.Orca.desktop";

/// The reader's install is under way (set by the UI thread as it starts it).
pub(crate) static INSTALLING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The reader was just started and does not go by its name yet (its own
/// scope, the shell and Python come first): the switch shows it on, and a
/// second "on" does not start a second one.
static STARTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn nearest(stops: &[f64], value: f64) -> usize {
    stops.iter().enumerate().min_by(|a, b| (a.1 - value).abs().total_cmp(&(b.1 - value).abs())).map_or(0, |(i, _)| i)
}

pub(crate) fn view(view: &mut ControlView) {
    let s = GolemSettings::load();
    view.subtitle = tr("Bigger, calmer, read aloud.").to_owned();
    let stops: Vec<f64> = TEXT_SIZES.iter().map(|t| t.0).collect();
    let lit = nearest(&stops, s.text_scale.unwrap_or(1.0));
    let sizes = TEXT_SIZES.iter().enumerate().map(|(i, (v, name))| choice_of(tr(name), i == lit, v.to_string())).collect();
    view.groups.push(Group { labelled: true, ..group_of(Some("Text size"), "access-text", sizes) });
    view.groups.push(crate::input_page::cursor_group(&s));
    let stops: Vec<f64> = MAGNIFIERS.iter().map(|t| t.0).collect();
    let lit = nearest(&stops, s.magnifier.unwrap_or(1.0));
    let zooms = MAGNIFIERS.iter().enumerate().map(|(i, (v, name))| choice_of(tr(name), i == lit, v.to_string())).collect();
    view.groups.push(Group { labelled: true, ..group_of(Some("Magnifier"), "magnifier", zooms) });
    view.groups.push(on_off_of(Some("Reduce motion"), "access-motion", s.reduce_motion.unwrap_or(false)));
    // THE STANDARD's two (D9, D4/D5): every glass solid; stronger supporting
    // text and lines, and no glass (`tokens.rs`).
    view.groups.push(on_off_of(Some("Reduce transparency"), "access-transparency", s.reduce_transparency.unwrap_or(false)));
    view.groups.push(on_off_of(Some("Increase contrast"), "access-contrast", s.increase_contrast.unwrap_or(false)));
    if crate::launch::on_path("orca") {
        view.groups.push(on_off_of(Some("Screen reader"), "access-reader", reader_on()));
    } else {
        let installing = INSTALLING.load(std::sync::atomic::Ordering::Relaxed);
        let word = if installing { tr("Installing the screen reader…") } else { tr("Install a screen reader (Orca)") };
        view.groups.push(Group { buttons: true, ..group_of(None, "access-reader-install", vec![choice_of(word, false, READER_ATTR)]) });
    }
    view.groups.push(Group { centred: true, ..line_of(tr("For more contrast, choose a high-contrast palette in Colours.").to_owned()) });
}

/// Whether Orca is running for this session: this user's, and alive — a
/// zombie matched `pgrep -x orca` too (2026-11-09: the switch stayed on
/// after Orca was stopped, and "on" never started it again).
fn reader_running() -> bool {
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() }.to_string();
    crate::controls::out_of("pgrep", &["-u", &uid, "-r", "R,S,D", "-x", "orca"]).is_some_and(|o| !o.trim().is_empty())
}

/// The switch's state: running, or on its way.
fn reader_on() -> bool {
    STARTING.load(std::sync::atomic::Ordering::Relaxed) || reader_running()
}

/// Start Orca the way an app is started (2026-11-09): detached, in its own
/// scope. As the dock's own child it was never reaped (a zombie once
/// stopped) and it went down with every restart of the dock's service.
/// The page is read again once it goes by its name, or gave up.
fn start_reader() {
    if let Err(e) = crate::launch::launch("orca", false, "") {
        tracing::warn!("accessibility: the screen reader did not start: {e:#}");
        return;
    }
    STARTING.store(true, std::sync::atomic::Ordering::Relaxed);
    let watch = std::thread::Builder::new().name("access-reader".into()).spawn(|| {
        for _ in 0..50 {
            if reader_running() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        STARTING.store(false, std::sync::atomic::Ordering::Relaxed);
        crate::controls::read_again("Accessibility");
    });
    if watch.is_err() {
        STARTING.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The reader's install finished, well or not (2026-11-09: an offline
/// install failed and the page said "Installing…" until the dock restarted).
pub(crate) fn install_done() {
    if INSTALLING.swap(false, std::sync::atomic::Ordering::Relaxed) {
        crate::controls::read_again("Accessibility");
    }
}

/// A pick on the worker. True when the key was this page's.
pub(crate) fn apply(key: &str, value: &str) -> bool {
    match key {
        "magnifier" => {
            if let Ok(z) = value.parse::<f64>() {
                GolemSettings::change(|s| {
                    s.magnifier = Some(z.clamp(1.0, 8.0));
                    s.store_input();
                });
            }
        }
        "access-reader" => {
            if value == "on" {
                if !reader_on() {
                    start_reader();
                }
            } else {
                crate::controls::run_of("pkill", &["-x", "orca"]);
            }
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sizes_light_the_nearest_stop() {
        let stops: Vec<f64> = TEXT_SIZES.iter().map(|t| t.0).collect();
        assert_eq!(nearest(&stops, 1.2), 1);
        assert_eq!(nearest(&stops, 1.6), 3);
        let stops: Vec<f64> = MAGNIFIERS.iter().map(|t| t.0).collect();
        assert_eq!(nearest(&stops, 1.0), 0);
    }
}

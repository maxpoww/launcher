//! THE LOCK SCREEN AND SLEEP (Max, 2026-11-06, the Controls gap audit: the
//! screen's lock stood fixed at five minutes and showed nowhere; the idle
//! times lived only in the gear box): Controls → LOCK SCREEN — after how
//! long away the screen locks, the password asked when the computer starts,
//! Lock now — and Controls → SLEEP — the screen off and the computer asleep
//! after how long, the lid.
//!
//! THE LOCK SCREEN IS GOLEM'S `lock` (2026-11-25, Max: "as reliable and
//! secure as possible"; Golem's `system/home/idle.nix`): every way the dock
//! locks goes through it (`lock_now`), never hyprlock bare — `lock` is the
//! one that starts the lock screen again if it dies (the session would stay
//! locked with nothing to type into), knows whether one is up already, and
//! opens the keyring after the password.
//!
//! The times are hypridle's: the gear box's own machinery (`gear_pages.rs`
//! `apply_idle`: Golem's config copied with the owner's numbers, a drop-in on
//! the unit), kept in the dock's settings (`Settings::lock_secs`,
//! `screen_off_secs`, `sleep_secs`; `None` = the system's own, `Some(0)` =
//! never) and applied on the UI thread, which owns them
//! (`App::control_pick`, keys `idle-*`). The password at start is Golem's
//! `lock --login`, the first thing the compositor starts: it reads the
//! owner's choice here (`GolemSettings::lock_at_start` in settings.json),
//! else the machine's (on unless its layer says otherwise) — so the switch
//! shows ON until the owner turns it off. A desktop that comes back after a
//! crash asks whatever it says. Lock now goes through the compositor too
//! (the lock screen must be its child, the one way it survives everything
//! else).

use crate::controls::{choice_of, group_of, line_of, on_off_of, ControlView, Group};
use crate::display::GolemSettings;
use crate::i18n::{fill, tr};
use crate::settings::Settings;

/// The times offered, in seconds (0 = never).
const TIMES: [u32; 7] = [0, 60, 300, 600, 900, 1800, 3600];

/// A time as a word: Never, 5 min, 1 h.
fn time_word(secs: u32) -> String {
    match secs {
        0 => tr("Never").to_owned(),
        s if s % 3600 == 0 => fill(tr("{n} h"), &[("n", &(s / 3600))]),
        s => fill(tr("{n} min"), &[("n", &(s / 60))]),
    }
}

/// The row of times, the one in use lit — the owner's, else the system's
/// own (`base`), else the nearest offered.
fn times_group(caption: &'static str, key: &'static str, now: u32) -> Group {
    let mut stops: Vec<u32> = TIMES.to_vec();
    if !stops.contains(&now) {
        stops.push(now);
        stops.sort_unstable();
    }
    let choices = stops.iter().map(|s| choice_of(time_word(*s), *s == now, s.to_string())).collect();
    Group { labelled: true, ..group_of(Some(caption), key, choices) }
}

/// The system's own times, from Golem's hypridle config: (lock, screen
/// off, sleep), a step it lacks = never. `None`: no config, idle is off on
/// this machine (`golem.home.idle.enable = false`).
fn base_times() -> Option<(u32, u32, u32)> {
    crate::gear_pages::idle_base_text().map(|base| times_of(&base))
}

fn times_of(base: &str) -> (u32, u32, u32) {
    let (screen, sleep) = crate::gear_pages::idle_base(base);
    let lock = crate::gear_pages::idle_lock_base(base);
    (lock.unwrap_or(0), screen.unwrap_or(0), sleep.unwrap_or(0))
}

/// Where nothing locks or sleeps on its own, one line says so in the times'
/// place (2026-11-09): the page showed 5, 6 and 15 min lit, picks saved and
/// lit, and none of it ever applied.
fn no_idle(view: &mut ControlView) {
    view.subtitle = String::new();
    view.groups.push(Group { centred: true, ..line_of(tr("This computer does not lock or sleep on its own.").to_owned()) });
}

/// Controls → Lock screen.
pub(crate) fn lock_view(view: &mut ControlView) {
    lock_times(view, base_times(), &Settings::load());
    let at_start = asks_at_start(&GolemSettings::load());
    view.groups.push(on_off_of(Some("Ask the password when the computer starts"), "lock-start", at_start));
    // THE LOOK (Max, 2026-11-26: "the same BG as on the desktop… a controls
    // button for lockscreen"): what the lock screen stands on.
    let gs = GolemSettings::load();
    let bg = gs.lock_background.as_deref().unwrap_or("wallpaper");
    view.groups.push(group_of(
        Some("Background"),
        "lock-bg",
        vec![
            choice_of(tr("Your wallpaper"), bg == "wallpaper", "wallpaper"),
            choice_of(tr("A picture"), bg == "picture", "picture"),
            choice_of(tr("Plain colour"), bg == "colour", "colour"),
        ],
    ));
    // WHAT IT SHOWS beyond the Standard's fixed parts (the clock and the day,
    // whose computer, Caps Lock and the layout, the network and the battery,
    // sleep; 2026-11-27, the study "The Standard lock screen"): each pill its
    // own switch, lit = shown. The weather asks a service on the internet:
    // off until chosen.
    view.groups.push(group_of(
        Some("On the lock screen"),
        "lock-show",
        vec![
            choice_of(tr("Music"), gs.lock_media != Some(false), "media"),
            choice_of(tr("Notifications"), gs.lock_notes != Some(false), "notes"),
            choice_of(tr("Weather"), gs.lock_weather == Some(true), "weather"),
        ],
    ));
    if crate::launch::on_path("hyprlock") {
        view.groups.push(Group { buttons: true, ..group_of(None, "lock-now", vec![choice_of(tr("Lock now"), false, "now")]) });
    }
    phones_view(view);
    // ITS OWN PICTURE (Max, 2026-11-26: "let me choose a different BG for
    // the lock screen"): the wallpapers' folder, what moves too; last on
    // the page, in the room left.
    if bg == "picture" {
        let found = crate::controls::lock_pictures();
        if found.is_empty() {
            view.groups.push(line_of(tr("Put pictures in Pictures/Wallpapers to choose one here.").to_owned()));
        } else {
            let choices = found
                .iter()
                .map(|p| {
                    let path = p.to_string_lossy().into_owned();
                    let name = p.file_stem().map(|s| s.to_string_lossy().replace(['-', '_'], " ")).unwrap_or_default();
                    choice_of(name, gs.lock_picture.as_deref() == Some(path.as_str()), path)
                })
                .collect();
            view.groups.push(Group { tiles: true, ..group_of(None, "lock-pic", choices) });
        }
    }
}

/// The switches' keys, a paired phone each (a group's key is fixed: the
/// phones are taken in the order `phone_unlock::phones` gives, by id).
const PHONE_KEYS: [&str; 4] = ["lock-phone-0", "lock-phone-1", "lock-phone-2", "lock-phone-3"];

/// UNLOCK WITH YOUR PHONE (`phone_unlock.rs`): a switch a paired phone, off
/// until the owner turns it on. Nothing shows without KDE Connect or a phone.
fn phones_view(view: &mut ControlView) {
    if !crate::launch::on_path("kdeconnect-cli") {
        return;
    }
    let phones = crate::phone_unlock::phones();
    if phones.is_empty() {
        return;
    }
    view.groups.push(line_of(tr("Unlock with your phone (KDE Connect)").to_owned()));
    for ((id, name), key) in phones.iter().zip(PHONE_KEYS) {
        let mut group = on_off_of(None, key, crate::phone_unlock::is_on(id));
        group.caption = Some(name.clone());
        if let Some(on) = group.choices.first_mut() {
            on.hint = Some(tr("Only once your password was typed since the computer started.").to_owned());
        }
        view.groups.push(group);
    }
}

/// Whether the computer asks the password as it starts: the owner's choice,
/// else Golem's own (`lock --login` asks).
fn asks_at_start(settings: &GolemSettings) -> bool {
    settings.lock_at_start.unwrap_or(true)
}

/// The lock screen's command: Golem's `lock` (`golem-lock-screen` on a
/// system from before 2026-11-22), hyprlock bare only where neither is.
pub(crate) fn lock_command() -> &'static str {
    ["lock", "golem-lock-screen"].into_iter().find(|c| crate::launch::on_path(c)).unwrap_or("hyprlock")
}

/// Lock the screen now, through the compositor (its child: a dock restart
/// or a service's must never take the lock screen with it).
pub(crate) fn lock_now() {
    crate::hypr::dispatch(&format!("hl.dsp.exec_cmd(\"{}\")", lock_command()));
}

/// The lock's time, and the subtitle that says when it comes: the screen
/// going off first locks it then (`gear_pages::idle_lock_at`), and the
/// page says so rather than light a time that never comes.
fn lock_times(view: &mut ControlView, base: Option<(u32, u32, u32)>, dock: &Settings) {
    let Some((lock, screen, _)) = base else { return no_idle(view) };
    let now = dock.lock_secs.unwrap_or(lock);
    let at = crate::gear_pages::idle_lock_at(now, dock.screen_off_secs.unwrap_or(screen));
    view.subtitle = if now == 0 {
        tr("The screen never locks by itself.").to_owned()
    } else if at < now {
        fill(tr("The screen locks as it goes off, after {n}. Your password opens it."), &[("n", &time_word(at))])
    } else {
        tr("Away for a while, the screen locks. Your password opens it.").to_owned()
    };
    view.groups.push(times_group("Lock after", "idle-lock", now));
}

/// Controls → Sleep.
pub(crate) fn sleep_view(view: &mut ControlView) {
    let dock = Settings::load();
    sleep_times(view, base_times(), &dock);
    if !crate::hypr::switch_names().is_empty() {
        view.groups.push(on_off_of(Some("Closing the lid does nothing"), "idle-lid", dock.lid_nothing));
    }
}

fn sleep_times(view: &mut ControlView, base: Option<(u32, u32, u32)>, dock: &Settings) {
    let Some((_, screen, sleep)) = base else { return no_idle(view) };
    let (screen, sleep) = (dock.screen_off_secs.unwrap_or(screen), dock.sleep_secs.unwrap_or(sleep));
    view.subtitle = tr("Left alone, the screen goes off, then the computer sleeps.").to_owned();
    view.groups.push(times_group("Screen off after", "idle-screen", screen));
    view.groups.push(times_group("Sleep after", "idle-sleep", sleep));
}

/// A pick on the worker (the UI thread takes the `idle-*` keys). True when
/// the key was this page's.
pub(crate) fn apply(key: &str, value: &str) -> bool {
    match key {
        "lock-start" => GolemSettings::change(|s| {
            s.lock_at_start = Some(value == "on");
            s.store();
        }),
        "lock-now" => lock_now(),
        "lock-bg" => {
            GolemSettings::change(|s| {
                s.lock_background = matches!(value, "colour" | "picture").then(|| value.to_owned());
                s.store();
            });
            crate::palette::lock_screen_refresh();
        }
        "lock-show" => {
            GolemSettings::change(|s| {
                match value {
                    "media" => s.lock_media = Some(s.lock_media == Some(false)),
                    "notes" => s.lock_notes = Some(s.lock_notes == Some(false)),
                    "weather" => s.lock_weather = Some(s.lock_weather != Some(true)),
                    _ => return,
                }
                s.store();
            });
            crate::palette::lock_screen_refresh();
        }
        "lock-pic" => {
            GolemSettings::change(|s| {
                s.lock_background = Some("picture".to_owned());
                s.lock_picture = Some(value.to_owned());
                s.store();
            });
            crate::palette::lock_screen_refresh();
        }
        key if PHONE_KEYS.contains(&key) => {
            let slot = PHONE_KEYS.iter().position(|k| *k == key).unwrap_or(usize::MAX);
            if let Some((id, _)) = crate::phone_unlock::phones().get(slot) {
                if let Err(e) = crate::phone_unlock::set(id, value == "on", tr("Unlock this computer")) {
                    tracing::warn!("lock screen: the phone's unlock could not be set: {e}");
                }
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
    fn a_time_not_offered_is_added_and_lit() {
        let g = times_group("Lock after", "idle-lock", 420);
        assert_eq!(g.choices.len(), TIMES.len() + 1);
        assert_eq!(g.choices.iter().find(|c| c.on).map(|c| c.value.as_str()), Some("420"));
        let g = times_group("Lock after", "idle-lock", 0);
        assert_eq!(g.choices.len(), TIMES.len());
        assert!(g.choices[0].on);
    }

    #[test]
    fn with_no_idle_config_one_line_stands_for_the_times() {
        let dock = Settings { lock_secs: Some(600), screen_off_secs: Some(60), ..Settings::default() };
        for page in [lock_times as fn(&mut ControlView, Option<(u32, u32, u32)>, &Settings), sleep_times] {
            let mut view = ControlView::default();
            page(&mut view, None, &dock);
            assert_eq!(view.groups.len(), 1);
            assert!(view.groups[0].centred && view.groups[0].choices.is_empty());
            assert!(view.subtitle.is_empty());
        }
        let mut view = ControlView::default();
        sleep_times(&mut view, Some((300, 360, 900)), &dock);
        assert_eq!(view.groups.iter().map(|g| g.key).collect::<Vec<_>>(), ["idle-screen", "idle-sleep"]);
    }

    #[test]
    fn a_lock_after_the_screen_off_says_it_comes_with_it() {
        let base = Some((300, 360, 900));
        let mut view = ControlView::default();
        lock_times(&mut view, base, &Settings { lock_secs: Some(600), ..Settings::default() });
        assert_eq!(view.subtitle, "The screen locks as it goes off, after 6 min. Your password opens it.");
        assert_eq!(view.groups[0].choices.iter().find(|c| c.on).map(|c| c.value.as_str()), Some("600"), "the pick stays lit");
        let mut view = ControlView::default();
        lock_times(&mut view, base, &Settings::default());
        assert_eq!(view.subtitle, "Away for a while, the screen locks. Your password opens it.");
        let mut view = ControlView::default();
        lock_times(&mut view, base, &Settings { lock_secs: Some(600), screen_off_secs: Some(0), ..Settings::default() });
        assert_eq!(view.subtitle, "Away for a while, the screen locks. Your password opens it.", "no screen off, the lock's own time");
    }

    #[test]
    fn the_password_at_start_shows_on_until_the_owner_turns_it_off() {
        // Golem's `lock --login` asks unless told not to: the switch must not
        // say off while the computer asks (it did, 2026-11-06 → 11-25).
        assert!(asks_at_start(&GolemSettings::default()));
        assert!(!asks_at_start(&GolemSettings { lock_at_start: Some(false), ..GolemSettings::default() }));
        assert!(asks_at_start(&GolemSettings { lock_at_start: Some(true), ..GolemSettings::default() }));
    }

    #[test]
    fn a_step_the_config_lacks_is_never() {
        assert_eq!(times_of("general {\n}\nlistener {\n  on-timeout=/x/golem-lock\n  timeout=300\n}\n"), (300, 0, 0));
    }
}

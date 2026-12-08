//! Battery OPTION — v3: the gear's battery pill carries the alarm (v2 was the bell).
//!
//! Senses only via the Brain ([`options_engine::SystemMetrics`], `/sys`
//! polled every 3 s by the system collector). Escalation ladder, all
//! states requiring *discharging* (plugging in clears everything):
//!
//! WHAT IS SEEN is the gear's battery pill (`moments.rs`, 2026-11-30: the
//! gear-moments study's decision 2 moved it off the bell): it stands beside
//! the gear, yellow, at 10 %; red and beating at 7 %; with the warning sign
//! (`battery_warning`) at the end.
//!
//! - **≤ 10 %** — one notification ("plug in"), and the battery pill.
//! - **≤ 7 %** — the pill **beats slowly**, and the
//!   machine **sleeps**, once a run down: the sleep IS the message — "plug
//!   in to keep using it" (Max, 2026-11-28). Woken again in this band, the
//!   person came back to it: it stays up.
//! - **≤ 5 %** — a COUNTDOWN of [`WARN_SECS`]: the pill wears the **warning
//!   sign**, the lock screen says why and how long is left
//!   ([`LOCK_WORDS`]), then the machine **hibernates**: the session goes to
//!   disk and comes back whole. Awake or just woken, every time, until it is
//!   plugged in (which ends the countdown at once). An UNLOCK during it gives
//!   the whole countdown again, and the gear says it: the person who just
//!   typed their password is never put away under their hands. A hibernate
//!   the system refuses (no swap) is a suspend instead; one that never
//!   happens is a suspend after [`HIBERNATE_PATIENCE`].
//!
//! WHY A MINUTE AND WORDS (2026-11-30, the dev box: "it wouldn't respond"):
//! at 2–5 % every wake hibernated it again 6 s later — once less than a second
//! after the password was typed. The 5 s warning sign was drawn on the gear,
//! UNDER the lock screen: three wakes showed the lock screen and then black,
//! with no word why. The fourth time the power button was held while the
//! session was being written; the image was incomplete and the session lost.
//!
//! ASLEEP, NOTHING HERE RUNS. 2026-11-28 the dev box slept at 5 % and woke
//! dead, the session gone: so a sleep that starts on a nearly empty battery
//! is the SYSTEM's to end — Golem's `power/low-battery.nix` sets a wake-up
//! and hibernates the machine if nobody came back by then.
//!
//! Wake detection: a snapshot gap counted on the BOOT clock (which runs
//! while the machine sleeps) and not on the monotonic one (which stops):
//! [`boot_clock`]. With `Instant` alone a sleep never showed, and until
//! 2026-11-28 the post-wake rung had never fired.

use std::time::{Duration, Instant};

use calloop::timer::{TimeoutAction, Timer};
use options_engine::ContextState;
use tracing::{info, warn};

use crate::App;

/// Discharging at or below this: the gear's battery pill + one notification.
pub(crate) const LOW_PCT: u8 = 10;
/// Discharging at or below this: the gear's battery pill beats and the machine sleeps
/// (once a run down — the message).
pub(crate) const SLEEP_PCT: u8 = 7;
/// Discharging at or below this: hibernate.
pub(crate) const HIBERNATE_PCT: u8 = 5;
/// The countdown before a hibernate: time to see why and reach the charger
/// (it was a 5 s sign, unseen under the lock screen). A minute of a nearly
/// empty battery is well under 1 % of it.
pub(crate) const WARN_SECS: u64 = 60;
/// The countdown's step: the lock screen's seconds.
const TICK: Duration = Duration::from_secs(1);
/// The lock screen's words during the countdown, under the runtime dir: Golem's
/// lock (`idle.nix`) shows this file's text, both stages, at the foot.
pub(crate) const LOCK_WORDS: &str = "golem/lock/battery";
/// The lock screen's symbol font (the lock's own: Propo, not the bar's Mono,
/// which draws a symbol a letter wide).
const LOCK_ICONS: &str = "JetBrainsMono Nerd Font Propo";
/// This much sleep between two snapshots counts as a wake.
const WAKE_GAP: Duration = Duration::from_secs(20);
/// A hibernate asked this long ago that never happened (we are still awake,
/// never slept) is given up for a plain suspend: asleep beats flat.
pub(crate) const HIBERNATE_PATIENCE: Duration = Duration::from_secs(120);
/// No AUTOMATIC sleep within this long of the daemon starting. Shipped without
/// it, the very first snapshot on a drained (or lying — old Acers chronically
/// report "discharging 0%" on AC) battery suspended the machine seconds after
/// the cursor appeared, on every boot, wake after wake: to the person standing
/// there the ISO simply "doesn't boot" (2026-09-03, the Air AND the Acer, the
/// same night). A machine that just booted has a person at it trying to use
/// it; "protecting the session" by killing a seconds-old session protects
/// nothing. All the *warnings* (the battery pill, its beat, the notification) still fire
/// instantly — only the ladder's sleep rungs wait.
pub(crate) const BOOT_GRACE: Duration = Duration::from_secs(180);
/// Consecutive snapshots in the sleep band (~3 s apart) required before any
/// auto-sleep: one flaky ACPI read must never put the machine down.
pub(crate) const SLEEP_STREAK: u8 = 3;

/// The battery alarm ladder (order matters: `>=` comparisons).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(crate) enum BatteryAlarm {
    #[default]
    None,
    /// ≤10% discharging: the battery pill beside the gear.
    Low,
    /// ≤7%: red accent beats; the machine sleeps once (the message).
    Beating,
    /// ≤5%: the pill wears the warning sign; the machine hibernates.
    Critical,
}

/// The alarm rung for one battery reading. Pure: `charging` clears everything
/// (whatever the gauge claims), a missing battery is calm, thresholds are the
/// `<=` ladder above. `on_charger` is a charger that CARRIES the machine
/// (`SystemMetrics::on_charger`): one plugged in while the battery still runs
/// down — a USB-C hub's few watts, 2026-12-04, the session lost — is no
/// charger here.
pub(crate) fn alarm_for(pct: Option<u8>, charging: bool, on_charger: bool) -> BatteryAlarm {
    let Some(pct) = pct else {
        return BatteryAlarm::None;
    };
    match pct {
        // On wall power the battery is not draining, whatever it reads — a
        // dead battery on AC reports "Not charging 0%", not a real 0% drain
        // (the ASUS X550LC, 2026-09-09). Clears the alarm like charging does.
        _ if charging || on_charger => BatteryAlarm::None,
        p if p <= HIBERNATE_PCT => BatteryAlarm::Critical,
        p if p <= SLEEP_PCT => BatteryAlarm::Beating,
        p if p <= LOW_PCT => BatteryAlarm::Low,
        _ => BatteryAlarm::None,
    }
}

/// What the sleep rungs do for one snapshot — the decision 92e97e6's two
/// guards protect, extracted pure so every rung and guard is testable (the
/// shipped showstopper class: this is the code path that once put a machine
/// down seconds after boot, and the VM gate can never exercise it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SleepDecision {
    /// No automatic sleep this snapshot.
    Stay,
    /// Sleep now: the 7 % message, or a 5 % hibernate that never happened.
    Suspend,
    /// 5 % or under, unplugged: the countdown, then hibernate.
    HibernateAfterAware,
}

/// Decide the sleep rung. Both guards precede everything: a freshly-booted
/// machine (BOOT_GRACE) or an unproven reading (SLEEP_STREAK) never sleeps
/// automatically. `suspend_armed` is the one-shot latch of the 7 % sleep (one
/// a run down); `hibernate_asked` is how long ago, awake, a hibernate was
/// asked for in this run down (None = not yet, or we have slept since);
/// `counting` = a countdown runs (its end asks for the hibernate).
pub(crate) fn sleep_decision(
    alarm: BatteryAlarm,
    woke: bool,
    suspend_armed: bool,
    hibernate_asked: Option<Duration>,
    counting: bool,
    since_start: Duration,
    streak: u8,
) -> SleepDecision {
    if alarm < BatteryAlarm::Beating {
        return SleepDecision::Stay;
    }
    if since_start < BOOT_GRACE || streak < SLEEP_STREAK {
        return SleepDecision::Stay;
    }
    if alarm == BatteryAlarm::Critical {
        return match hibernate_asked {
            _ if woke => SleepDecision::HibernateAfterAware,
            // The countdown already runs: it ends in the hibernate.
            _ if counting => SleepDecision::Stay,
            None => SleepDecision::HibernateAfterAware,
            // Asked, and we are still here, never having slept: it did not
            // happen. Asleep at least.
            Some(waited) if waited >= HIBERNATE_PATIENCE => SleepDecision::Suspend,
            Some(_) => SleepDecision::Stay,
        };
    }
    // 7 % → 5 %: the sleep is the message, once a run down. Woken in this
    // band, the person came back to it — let them work on until 5 %.
    if !woke && suspend_armed {
        SleepDecision::Suspend
    } else {
        SleepDecision::Stay
    }
}

/// Time since boot INCLUDING time asleep (CLOCK_BOOTTIME). `Instant` is
/// CLOCK_MONOTONIC on Linux, which stops while the machine sleeps.
pub(crate) fn boot_clock() -> Duration {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid out-pointer; CLOCK_BOOTTIME exists on every
    // kernel Golem runs.
    if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) } != 0 {
        return Duration::ZERO;
    }
    Duration::new(
        ts.tv_sec.max(0) as u64,
        ts.tv_nsec.clamp(0, 999_999_999) as u32,
    )
}

/// Whether the machine slept between two snapshots: the boot clock moved
/// further than the monotonic one by more than [`WAKE_GAP`].
pub(crate) fn slept_between(boot_step: Duration, mono_step: Duration) -> bool {
    boot_step.saturating_sub(mono_step) > WAKE_GAP
}

impl App {
    /// THE LID, LOOKED AT AFTER EVERY WAKE (Max, 2026-12-08: "second time i
    /// come back from sleep and my pc dont reconoice my build in monitor").
    /// The lid shut with another screen on turns the built-in off; a lid
    /// opened while the machine was asleep or hibernated sends no switch
    /// event (the compositor's libinput does not report what changed while it
    /// was suspended), so the built-in stayed off with the lid open — twice
    /// after a hibernation, until the other screen was unplugged. Looked at
    /// now, and again as the screens come back from the sleep.
    pub(crate) fn lid_after_wake(&mut self) {
        self.monitors_lid();
        for secs in [1, 4] {
            let again = self.loop_handle.insert_source(Timer::from_duration(Duration::from_secs(secs)), |_, _, app: &mut App| {
                app.monitors_lid();
                TimeoutAction::Drop
            });
            if let Err(e) = again {
                warn!("battery: cannot look at the lid again after the wake ({e})");
            }
        }
    }

    /// React to a Brain snapshot's battery state. Called from `on_brain`.
    pub(crate) fn check_battery(&mut self, ctx: &ContextState) {
        // Wake detection first: time asleep since the last snapshot.
        let (mono, boot) = (Instant::now(), boot_clock());
        let woke = self
            .battery_last_snapshot
            .is_some_and(|(m, b)| slept_between(boot.saturating_sub(b), mono - m));
        let first = self.battery_last_snapshot.is_none();
        self.battery_last_snapshot = Some((mono, boot));

        let alarm = alarm_for(
            ctx.metrics.battery_pct,
            ctx.metrics.is_charging,
            ctx.metrics.on_charger(),
        );
        let pct = ctx.metrics.battery_pct.unwrap_or(0);
        // In the ladder while plugged in: a charger that does not keep up
        // (`on_charger` is false). The words say so, not "plug in".
        self.battery_weak = ctx.metrics.on_ac;
        let prev = self.battery_alarm;
        self.set_battery_alarm(alarm);
        // Streak of consecutive readings in the sleep band — the sleep rungs'
        // evidence.
        self.battery_sleep_streak = if alarm >= BatteryAlarm::Beating {
            self.battery_sleep_streak.saturating_add(1)
        } else {
            0
        };
        if first {
            // A dock that died mid-countdown left its words on the lock.
            clear_lock_words();
        }
        if woke {
            // Whatever was asked before the sleep is over (a countdown that
            // ran into it too); and a wake in the band is the person back at
            // it — the 7 % message has been seen.
            self.battery_hibernate_asked = None;
            self.battery_count_end();
            if alarm >= BatteryAlarm::Beating {
                self.battery_suspend_armed = false;
            }
            info!("battery: woke at {pct}% ({alarm:?})");
            self.lid_after_wake();
        }

        // One notification on entering the ladder (not on every state walk).
        if prev == BatteryAlarm::None && alarm >= BatteryAlarm::Low {
            // Plugged in and still running down: say the charger is the
            // matter, or "plug in" reads as nonsense to someone who is.
            let weak = self.battery_weak;
            info!(
                "battery: {pct}% discharging — notifying{}",
                if weak {
                    " (the charger is not keeping up)"
                } else {
                    ""
                }
            );
            let words = if weak {
                crate::i18n::tr("Battery at {pct}% — the charger is not keeping up.")
            } else {
                crate::i18n::tr("Battery at {pct}% — plug in soon.")
            };
            notify(&words.replace("{pct}", &pct.to_string()));
        }

        // Re-arm whenever we're out of the bands (plugged in, or charged past).
        if alarm < BatteryAlarm::Beating {
            self.battery_suspend_armed = true;
        }
        if alarm < BatteryAlarm::Critical {
            self.battery_hibernate_asked = None;
            if self.battery_aware_until.is_some() {
                // Plugged in (or a better reading): the countdown is off.
                info!("battery: {pct}% — the countdown is off");
                self.battery_count_end();
                self.draw_options();
            }
        }
        self.battery_lock_seen();
        match sleep_decision(
            alarm,
            woke,
            self.battery_suspend_armed,
            self.battery_hibernate_asked.map(|t| t.elapsed()),
            self.battery_aware_until.is_some(),
            self.battery_started.elapsed(),
            self.battery_sleep_streak,
        ) {
            SleepDecision::Stay => {}
            // 5 % or under, unplugged → the countdown, then hibernate (awake,
            // and again on every wake, per the spec).
            SleepDecision::HibernateAfterAware => self.battery_count_start(pct),
            SleepDecision::Suspend if alarm == BatteryAlarm::Critical => {
                // The hibernate never happened: asleep beats flat. Asked again
                // from scratch after this.
                self.battery_hibernate_asked = None;
                warn!("battery: {pct}% — the hibernate did not happen; suspending instead");
                sleep_machine("suspend");
            }
            SleepDecision::Suspend => {
                // 7 %, awake: the message — sleep, once a run down.
                self.battery_suspend_armed = false;
                warn!("battery: {pct}% and discharging — sleeping: plug in to keep using it");
                sleep_machine("suspend");
            }
        }
    }

    /// The countdown before a hibernate: [`WARN_SECS`], the warning sign on the
    /// gear, the words and the seconds on the lock screen, a tick a second.
    /// Ends in the hibernate unless the charger comes, the machine sleeps
    /// meanwhile (the next snapshot decides afresh), or a newer one starts.
    fn battery_count_start(&mut self, pct: u8) {
        if self.battery_weak {
            warn!(
                "battery: {pct}% and the charger is not keeping up — hibernating in {WARN_SECS} s"
            );
        } else {
            warn!("battery: {pct}% unplugged — hibernating in {WARN_SECS} s unless plugged in");
        }
        self.battery_count_gen += 1;
        let gen = self.battery_count_gen;
        self.battery_aware_until = Some(Instant::now() + Duration::from_secs(WARN_SECS));
        self.battery_lock_was = crate::stats::lock_screen_up().is_some();
        self.schedule_moments_frame();
        self.battery_lock_words();
        if !self.battery_lock_was {
            // On the desktop: the gear says it (on the lock, its words do).
            self.moment_battery_warn();
        }
        let mut last = (Instant::now(), boot_clock());
        let timer = Timer::from_duration(TICK);
        let r = self.loop_handle.insert_source(timer, move |_, _, app: &mut App| {
            if app.battery_count_gen != gen {
                return TimeoutAction::Drop;
            }
            let (mono, boot) = (Instant::now(), boot_clock());
            let slept = slept_between(boot.saturating_sub(last.1), mono - last.0);
            last = (mono, boot);
            let Some(at) = app.battery_aware_until else {
                return TimeoutAction::Drop;
            };
            if slept || app.battery_alarm != BatteryAlarm::Critical {
                // Slept meanwhile (the system's own low-battery hibernate, a
                // lid), or plugged in: this countdown is over.
                app.battery_count_end();
                app.draw_options();
                return TimeoutAction::Drop;
            }
            if mono >= at {
                app.battery_count_end();
                app.battery_hibernate_asked = Some(Instant::now());
                app.draw_options();
                warn!("battery: hibernating to preserve the session");
                sleep_machine("hibernate");
                return TimeoutAction::Drop;
            }
            app.battery_lock_words();
            TimeoutAction::ToDuration(TICK)
        });
        if let Err(e) = r {
            // No clock for the countdown: hibernate now, as before it.
            warn!("battery: no countdown ({e}); hibernating now");
            self.battery_count_end();
            self.battery_hibernate_asked = Some(Instant::now());
            sleep_machine("hibernate");
        }
    }

    /// The countdown over (done, plugged in, slept): its sign and words go.
    fn battery_count_end(&mut self) {
        self.battery_count_gen += 1;
        if self.battery_aware_until.take().is_some() {
            self.schedule_moments_frame();
        }
        clear_lock_words();
    }

    /// The lock screen's words for the countdown's seconds left.
    fn battery_lock_words(&self) {
        let Some(at) = self.battery_aware_until else {
            return;
        };
        let left = at.saturating_duration_since(Instant::now());
        // Rounded up: "in 1 s" until the end, never "in 0 s".
        let secs = left.as_secs() + u64::from(left.subsec_nanos() > 0);
        let [r, g, b, _] = crate::palette::danger_srgb();
        let hex = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
        let head = if self.battery_weak {
            crate::i18n::tr("Battery empty — the charger is not keeping up")
        } else {
            crate::i18n::tr("Battery empty — connect the charger")
        };
        let text = lock_words(
            head,
            &crate::i18n::fill(
                crate::i18n::tr("In {secs} s your session is saved and the computer turns off"),
                &[("secs", &secs)],
            ),
            [hex(r), hex(g), hex(b)],
        );
        write_lock_words(&text);
    }

    /// A look at the lock screen (its folder changed, a Brain snapshot): an
    /// UNLOCK during the countdown gives the whole countdown again, from now,
    /// and the gear says it — the person who just typed their password is
    /// never put away under their hands.
    pub(crate) fn battery_lock_seen(&mut self) {
        let up = crate::stats::lock_screen_up().is_some();
        let was = std::mem::replace(&mut self.battery_lock_was, up);
        if !was || up {
            return;
        }
        let Some(at) = self.battery_aware_until else {
            return;
        };
        let fresh = Instant::now() + Duration::from_secs(WARN_SECS);
        if fresh > at {
            info!("battery: unlocked during the countdown — {WARN_SECS} s from now");
            self.battery_aware_until = Some(fresh);
        }
        self.moment_battery_warn();
    }

    /// Transition the alarm state, and the gear's battery pill follows.
    fn set_battery_alarm(&mut self, alarm: BatteryAlarm) {
        if self.battery_alarm == alarm {
            return;
        }
        info!("battery alarm: {:?} → {alarm:?}", self.battery_alarm);
        self.battery_alarm = alarm;
        self.schedule_moments_frame();
    }

    /// Whether the battery's pill wears the warning sign: at Critical, and
    /// during the countdown before a hibernate (`moments.rs`).
    pub(crate) fn battery_warning(&self) -> bool {
        self.battery_alarm == BatteryAlarm::Critical || self.battery_aware_until.is_some()
    }
}

/// Fire a desktop notification through the session bus. `busctl` ships with
/// systemd, so it exists on every Golem machine; failure is logged, never
/// fatal.
fn notify(body: &str) {
    let r = std::process::Command::new("busctl")
        .args([
            "--user",
            "call",
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
            "Notify",
            "susssasa{sv}i",
            "waverunner",
            "0",
            "battery-caution",
            crate::i18n::tr("Battery low"),
            body,
            "0",
            "0",
            "10000",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Err(e) = r {
        warn!("battery: notification failed to spawn: {e}");
    }
}

/// The lock screen's two lines (Pango markup, as its labels read it): the
/// battery's alert symbol in `red` and what to do, then what happens when.
fn lock_words(head: &str, then: &str, red: [u8; 3]) -> String {
    let [r, g, b] = red;
    format!(
        "<span font_family='{LOCK_ICONS}' foreground='#{r:02x}{g:02x}{b:02x}'>\u{f0083}</span>  {}\n<span alpha='72%' size='86%'>{}</span>\n",
        markup_escape(head),
        markup_escape(then)
    )
}

/// Words as Pango markup's text (a translation may hold `&`).
fn markup_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn lock_words_path() -> Option<std::path::PathBuf> {
    let run = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(std::path::PathBuf::from(run).join(LOCK_WORDS))
}

/// Written whole (a part, then renamed): the lock reads it every second.
fn write_lock_words(text: &str) {
    let Some(file) = lock_words_path() else {
        return;
    };
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let part = file.with_extension("part");
    if let Err(e) = std::fs::write(&part, text).and_then(|()| std::fs::rename(&part, &file)) {
        let _ = std::fs::remove_file(&part);
        warn!("battery: the lock screen's words not written: {e}");
    }
}

fn clear_lock_words() {
    if let Some(file) = lock_words_path() {
        let _ = std::fs::remove_file(file);
    }
}

/// `systemctl suspend|hibernate` on a thread of its own. A hibernate the
/// system refuses (logind says no: no swap, no resume device) is a suspend
/// instead. A test rig runs on the machine itself: it never sleeps it.
fn sleep_machine(verb: &'static str) {
    if std::env::var_os("GOLEM_RIG").is_some() {
        info!("battery: a rig — would {verb}");
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("battery-sleep".into())
        .spawn(move || {
            if !systemctl(verb) && verb == "hibernate" {
                warn!("battery: hibernate refused; suspending instead");
                systemctl("suspend");
            }
        });
    if let Err(e) = spawned {
        warn!("battery: no thread for {verb}: {e}");
    }
}

/// Run `systemctl <verb>`; whether it was accepted.
fn systemctl(verb: &str) -> bool {
    match std::process::Command::new("systemctl").arg(verb).output() {
        Ok(o) if o.status.success() => true,
        Ok(o) => {
            warn!(
                "battery: systemctl {verb}: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            );
            false
        }
        Err(e) => {
            warn!("battery: cannot run systemctl {verb}: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ladder's rungs at their exact boundaries, and the two absolute
    /// clears: charging (whatever the gauge claims — old Acers report
    /// "discharging 0%" on AC, so plugging in must beat any percentage), and
    /// a machine with no battery at all (the VM, desktops).
    #[test]
    fn alarm_ladder_boundaries_and_clears() {
        assert_eq!(alarm_for(None, false, false), BatteryAlarm::None);
        assert_eq!(alarm_for(Some(100), false, false), BatteryAlarm::None);
        assert_eq!(alarm_for(Some(11), false, false), BatteryAlarm::None);
        assert_eq!(alarm_for(Some(10), false, false), BatteryAlarm::Low);
        assert_eq!(alarm_for(Some(8), false, false), BatteryAlarm::Low);
        assert_eq!(alarm_for(Some(7), false, false), BatteryAlarm::Beating);
        assert_eq!(alarm_for(Some(6), false, false), BatteryAlarm::Beating);
        assert_eq!(alarm_for(Some(5), false, false), BatteryAlarm::Critical);
        assert_eq!(alarm_for(Some(0), false, false), BatteryAlarm::Critical);
        // Charging clears EVERY rung, including the lying-gauge 0%.
        for pct in [0, 3, 5, 7, 10] {
            assert_eq!(
                alarm_for(Some(pct), true, false),
                BatteryAlarm::None,
                "{pct}%"
            );
        }
        // On AC clears EVERY rung too: a dead battery on wall power reads
        // "Not charging 0%" (the ASUS X550LC, #38) — not a real drain.
        for pct in [0, 3, 5, 7, 10] {
            assert_eq!(
                alarm_for(Some(pct), false, true),
                BatteryAlarm::None,
                "{pct}% on AC"
            );
        }
    }

    const UP: Duration = Duration::from_secs(3600);

    fn decide(alarm: BatteryAlarm, woke: bool, armed: bool, asked: Option<u64>) -> SleepDecision {
        sleep_decision(
            alarm,
            woke,
            armed,
            asked.map(Duration::from_secs),
            false,
            UP,
            SLEEP_STREAK,
        )
    }

    /// The shipped-showstopper guard (92e97e6): within BOOT_GRACE nothing
    /// sleeps automatically — not the 7 % sleep, not the 5 % hibernate — no
    /// matter how low the reading claims to be.
    #[test]
    fn boot_grace_blocks_every_sleep_rung() {
        let just_booted = Duration::from_secs(3); // the first brain snapshot
        for alarm in [BatteryAlarm::Beating, BatteryAlarm::Critical] {
            for woke in [false, true] {
                assert_eq!(
                    sleep_decision(alarm, woke, true, None, false, just_booted, 200),
                    SleepDecision::Stay,
                    "{alarm:?} woke={woke}"
                );
            }
        }
        // One tick before the boundary still holds; at the boundary it acts.
        let before = BOOT_GRACE - Duration::from_millis(1);
        assert_eq!(
            sleep_decision(
                BatteryAlarm::Beating,
                false,
                true,
                None,
                false,
                before,
                SLEEP_STREAK
            ),
            SleepDecision::Stay
        );
        assert_eq!(
            sleep_decision(
                BatteryAlarm::Beating,
                false,
                true,
                None,
                false,
                BOOT_GRACE,
                SLEEP_STREAK
            ),
            SleepDecision::Suspend
        );
    }

    /// One flaky ACPI read must never put the machine down: the streak has to
    /// reach SLEEP_STREAK consecutive snapshots first (a reset streak — a
    /// single good reading in between — starts the count over upstream).
    #[test]
    fn streak_blocks_until_proven() {
        for streak in 0..SLEEP_STREAK {
            for alarm in [BatteryAlarm::Beating, BatteryAlarm::Critical] {
                for woke in [false, true] {
                    assert_eq!(
                        sleep_decision(alarm, woke, true, None, false, UP, streak),
                        SleepDecision::Stay,
                        "streak={streak} {alarm:?} woke={woke}"
                    );
                }
            }
        }
        assert_eq!(
            decide(BatteryAlarm::Beating, false, true, None),
            SleepDecision::Suspend
        );
    }

    /// 7 %: the sleep is the message — once a run down, awake only; a wake in
    /// the band is the person back at it, and they work on.
    #[test]
    fn seven_percent_sleeps_once() {
        assert_eq!(
            decide(BatteryAlarm::Beating, false, true, None),
            SleepDecision::Suspend
        );
        // The latch spent: no second sleep from continued 6-7 % reads.
        assert_eq!(
            decide(BatteryAlarm::Beating, false, false, None),
            SleepDecision::Stay
        );
        // Woken in the band (armed or not): stay up.
        for armed in [true, false] {
            assert_eq!(
                decide(BatteryAlarm::Beating, true, armed, None),
                SleepDecision::Stay
            );
        }
    }

    /// 5 %: hibernate — awake, and on every wake; asked once (the awareness
    /// pause runs meanwhile), and a hibernate that never happened becomes a
    /// suspend after HIBERNATE_PATIENCE.
    #[test]
    fn five_percent_hibernates() {
        for armed in [true, false] {
            for woke in [false, true] {
                assert_eq!(
                    decide(BatteryAlarm::Critical, woke, armed, None),
                    SleepDecision::HibernateAfterAware,
                    "armed={armed} woke={woke}"
                );
            }
        }
        // Asked a moment ago: wait for it (no second pause on the next reads).
        assert_eq!(
            decide(BatteryAlarm::Critical, false, false, Some(3)),
            SleepDecision::Stay
        );
        let patience = HIBERNATE_PATIENCE.as_secs();
        assert_eq!(
            decide(BatteryAlarm::Critical, false, false, Some(patience - 1)),
            SleepDecision::Stay
        );
        // Still here, never slept: it did not happen — asleep at least.
        assert_eq!(
            decide(BatteryAlarm::Critical, false, false, Some(patience)),
            SleepDecision::Suspend
        );
        // A wake always asks again.
        assert_eq!(
            decide(BatteryAlarm::Critical, true, false, Some(patience * 9)),
            SleepDecision::HibernateAfterAware
        );
    }

    /// Above 7 % (or plugged in) nothing ever sleeps, guards or no guards.
    #[test]
    fn calm_never_sleeps() {
        for alarm in [BatteryAlarm::None, BatteryAlarm::Low] {
            for woke in [false, true] {
                assert_eq!(
                    sleep_decision(alarm, woke, true, None, false, UP, 200),
                    SleepDecision::Stay,
                    "{alarm:?}"
                );
            }
        }
    }

    /// A wake is time the BOOT clock counted and the monotonic one did not:
    /// the 3 s between two snapshots is no wake however the loop was late,
    /// an hour asleep inside those 3 s is.
    #[test]
    fn a_wake_is_boot_time_not_monotonic_time() {
        let s = Duration::from_secs;
        assert!(!slept_between(s(3), s(3)));
        assert!(
            !slept_between(s(90), s(90)),
            "a stalled loop is not a sleep"
        );
        assert!(!slept_between(s(3) + WAKE_GAP, s(3)));
        assert!(slept_between(s(3) + WAKE_GAP + s(1), s(3)));
        assert!(slept_between(s(3603), s(3)), "an hour asleep");
        // The clocks never run backwards, but a bad read must not panic.
        assert!(!slept_between(s(0), s(5)));
        // The boot clock reads, and runs at least as fast as the monotonic.
        let (b0, m0) = (boot_clock(), Instant::now());
        assert!(b0 > Duration::ZERO);
        let (b1, m1) = (boot_clock(), Instant::now());
        assert!(!slept_between(b1 - b0, m1 - m0));
    }

    /// The countdown runs: no second one is started by the next reads, and a
    /// hibernate asked long ago does not turn into a suspend meanwhile; a wake
    /// starts it again (whatever ran before the sleep is over).
    #[test]
    fn a_countdown_is_waited_for() {
        let dec = |woke, asked: Option<u64>, counting| {
            sleep_decision(
                BatteryAlarm::Critical,
                woke,
                false,
                asked.map(Duration::from_secs),
                counting,
                UP,
                SLEEP_STREAK,
            )
        };
        assert_eq!(dec(false, None, true), SleepDecision::Stay);
        assert_eq!(
            dec(false, Some(HIBERNATE_PATIENCE.as_secs() * 3), true),
            SleepDecision::Stay
        );
        assert_eq!(dec(true, None, true), SleepDecision::HibernateAfterAware);
        // The guards still come first.
        assert_eq!(
            sleep_decision(BatteryAlarm::Critical, true, false, None, true, Duration::from_secs(3), 9),
            SleepDecision::Stay
        );
    }

    /// The lock screen's words: the red symbol, the two lines as Pango
    /// reads them, a translation's `&` or `<` never taken for markup.
    #[test]
    fn lock_words_are_markup_safe() {
        let t = lock_words("Akku leer & <bald>", "In 9 s", [0xff, 0x5b, 0x52]);
        assert!(t.contains("foreground='#ff5b52'"), "{t}");
        assert!(t.contains("Akku leer &amp; &lt;bald&gt;"), "{t}");
        assert_eq!(t.lines().count(), 2, "{t}");
        assert!(t.lines().nth(1).is_some_and(|l| l.contains("In 9 s")), "{t}");
        assert!(t.contains(LOCK_ICONS));
    }
}

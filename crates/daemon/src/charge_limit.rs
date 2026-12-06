//! THE BATTERY'S CHARGE LIMIT: the battery held short of full, for its health
//! (the gear box's Battery page, "Stop charging at 80%", and Controls → Battery).
//!
//! Laptops offer it in two ways the kernel shows: a stop THRESHOLD,
//! `charge_control_end_threshold` (ThinkPad, ASUS, Framework…), or a CHARGE TYPE,
//! `charge_types` offering `Long_Life` (Lenovo's IdeaPad and Yoga "conservation
//! mode", through `ideapad_laptop`). Only the threshold was known, so the switch
//! never showed on Max's Slim Pro 9 (2026-12-05).
//!
//! UPower knows both and is asked first, the way GNOME asks it:
//! `EnableChargeThreshold` on the battery's device. Polkit lets the owner of an
//! active session in without a password, and UPower keeps the choice in its own
//! state and puts it back at its next start. Where it cannot — no daemon, or a
//! threshold battery without its `CHARGE_LIMIT` (NixOS does not install UPower's
//! hardware database, so on Golem that is every threshold battery today) — the
//! threshold file is written as before (Golem's `desktop/care.nix` hands that one
//! file to the owner).
//!
//! The switch shows what the BATTERY says (a threshold under 100, the charge type
//! in use), so a limit set before, or by something else, shows as it is; UPower's
//! own word counts only for a battery that says neither. UPower answers "done" for
//! a charge type it could not write, so a change is read back from the battery.
//!
//! Called on worker threads only (the sys worker, the settings' worker): a question
//! to UPower may wait up to `PATIENCE`.

use std::future::Future;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tracing::{info, warn};
use zbus::proxy::CacheProperties;
use zbus::zvariant::OwnedObjectPath;
use zbus::{Connection, Proxy};

const UPOWER: &str = "org.freedesktop.UPower";
const UPOWER_PATH: &str = "/org/freedesktop/UPower";
const DEVICE: &str = "org.freedesktop.UPower.Device";
/// What a question to UPower is given.
const PATIENCE: Duration = Duration::from_secs(4);
/// How long UPower's word on a battery is kept. Whether it can hold the battery
/// does not change while it runs; a daemon that had no answer is asked again after.
const KEEP: Duration = Duration::from_secs(60);
/// The stop written to the threshold file when UPower cannot set it.
const STOP_AT: u8 = 80;
/// The charge type that holds the battery short of full.
const LONG_LIFE: &str = "Long_Life";
const THRESHOLD: &str = "charge_control_end_threshold";
const TYPES: &str = "charge_types";

/// What the battery itself says about being held short of full.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Said {
    /// A stop threshold, in percent.
    Threshold(u8),
    /// Charge types that offer `Long_Life`: whether it is the one in use.
    Types { long_life: bool },
    /// Neither.
    Nothing,
}

fn said(dir: &Path) -> Said {
    let stop = std::fs::read_to_string(dir.join(THRESHOLD))
        .ok()
        .and_then(|v| v.trim().parse::<u8>().ok());
    if let Some(stop) = stop {
        return Said::Threshold(stop);
    }
    std::fs::read_to_string(dir.join(TYPES)).map_or(Said::Nothing, |t| types_said(&t))
}

/// `charge_types` lists the types offered with the one in use in brackets:
/// "[Standard] Long_Life".
fn types_said(types: &str) -> Said {
    types
        .split_whitespace()
        .find(|word| word.trim_start_matches('[').trim_end_matches(']') == LONG_LIFE)
        .map_or(Said::Nothing, |word| Said::Types { long_life: word.starts_with('[') })
}

/// Whether the battery says it is held; `None` when it says nothing about it.
/// A threshold of 0 or 100 is the drivers' "no limit".
fn held(said: Said) -> Option<bool> {
    match said {
        Said::Threshold(stop) => Some(stop > 0 && stop < 100),
        Said::Types { long_life } => Some(long_life),
        Said::Nothing => None,
    }
}

/// What the switch shows: whether the battery is held, where it can be set from
/// here; `None` where it cannot (the switch is then left out). `up` is UPower's
/// word where UPower can set it; `writable`, whether the threshold file is ours.
fn shown(said: Said, writable: bool, up: Option<bool>) -> Option<bool> {
    let ours = writable && matches!(said, Said::Threshold(_));
    if up.is_none() && !ours {
        return None;
    }
    held(said).or(up)
}

fn threshold_writable(dir: &Path) -> bool {
    std::fs::OpenOptions::new().write(true).open(dir.join(THRESHOLD)).is_ok()
}

/// Whether the battery at `dir` is held short of full, where that can be set
/// from here; `None` where it cannot.
pub(crate) fn read(dir: &Path) -> Option<bool> {
    let up = name_of(dir).and_then(word).filter(|w| w.can).map(|w| w.on);
    shown(said(dir), threshold_writable(dir), up)
}

/// Hold the battery at `dir` short of full, or let it fill. Whether the battery
/// now says what was asked (UPower's word, for a battery that says nothing).
pub(crate) fn set(dir: &Path, on: bool) -> bool {
    let what = if on { "held at 80%" } else { "let to fill" };
    if let Some(up) = name_of(dir).and_then(word).filter(|w| w.can) {
        let asked = ask(async { enable_on(&system().await?, &up.path, on).await });
        forget();
        match asked {
            Err(e) => warn!("charge limit: UPower would not: {e}"),
            Ok(()) => match settled(dir, on) {
                Some(now) if now == on => {
                    info!("charge limit: the battery is {what} (UPower)");
                    return true;
                }
                Some(_) => warn!("charge limit: UPower said yes, the battery did not change"),
                None => {
                    let took = name_of(dir).and_then(word).is_some_and(|w| w.on == on);
                    if took {
                        info!("charge limit: the battery is {what} (UPower's word)");
                    }
                    return took;
                }
            },
        }
    }
    // UPower could not, or did not: the threshold file, where it is ours.
    if threshold_writable(dir) {
        let stop = if on { STOP_AT } else { 100 };
        match std::fs::write(dir.join(THRESHOLD), stop.to_string()) {
            Ok(()) => info!("charge limit: the battery is {what} (its threshold)"),
            Err(e) => warn!("charge limit: writing the threshold: {e}"),
        }
    }
    held(said(dir)) == Some(on)
}

/// What the battery says once it has had a moment: a charge type is set through
/// the firmware.
fn settled(dir: &Path, on: bool) -> Option<bool> {
    for _ in 0..5 {
        if held(said(dir))? == on {
            return Some(on);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    held(said(dir))
}

fn name_of(dir: &Path) -> Option<&str> {
    dir.file_name()?.to_str()
}

// ------------------------------------------------------------------ UPower

/// UPower's word on one battery.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Word {
    path: String,
    /// It can hold this battery short of full.
    can: bool,
    /// It says it does.
    on: bool,
}

struct Kept {
    name: String,
    at: Instant,
    word: Option<Word>,
}

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

/// UPower's word on the battery named `name` (its kernel name: "BAT1"), kept
/// `KEEP`; `None` without a daemon or a device of that name.
fn word(name: &str) -> Option<Word> {
    let mut kept = KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(k) = kept.as_ref().filter(|k| k.name == name && k.at.elapsed() < KEEP) {
        return k.word.clone();
    }
    let word = ask(async { word_on(&system().await?, name).await }).ok().flatten();
    *kept = Some(Kept { name: name.to_owned(), at: Instant::now(), word: word.clone() });
    word
}

fn forget() {
    *KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

fn ask<T>(question: impl Future<Output = zbus::Result<T>>) -> Result<T, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        match tokio::time::timeout(PATIENCE, question).await {
            Ok(answer) => answer.map_err(|e| e.to_string()),
            Err(_) => Err(format!("no answer in {} s", PATIENCE.as_secs())),
        }
    })
}

#[cfg(test)]
thread_local! {
    /// A test's private bus, standing in for the system's.
    static TEST_BUS: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

async fn system() -> zbus::Result<Connection> {
    #[cfg(test)]
    {
        if let Some(address) = TEST_BUS.with(|bus| bus.borrow().clone()) {
            return zbus::connection::Builder::address(address.as_str())?.build().await;
        }
    }
    Connection::system().await
}

async fn device<'a>(conn: &'a Connection, path: &'a str) -> zbus::Result<Proxy<'a>> {
    zbus::proxy::Builder::new(conn)
        .destination(UPOWER)?
        .path(path)?
        .interface(DEVICE)?
        .cache_properties(CacheProperties::No)
        .build()
        .await
}

/// A device's kernel name is its `NativePath`, bare ("BAT1") or as a path.
fn names_it(native: &str, name: &str) -> bool {
    native == name || native.rsplit('/').next() == Some(name)
}

async fn word_on(conn: &Connection, name: &str) -> zbus::Result<Option<Word>> {
    let upower: Proxy<'_> = zbus::proxy::Builder::new(conn)
        .destination(UPOWER)?
        .path(UPOWER_PATH)?
        .interface(UPOWER)?
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let paths: Vec<OwnedObjectPath> = upower.call("EnumerateDevices", &()).await?;
    for path in paths {
        let path = path.as_str().to_owned();
        let dev = device(conn, &path).await?;
        let Ok(native) = dev.get_property::<String>("NativePath").await else {
            continue;
        };
        if !names_it(&native, name) {
            continue;
        }
        // A UPower older than 1.90 has neither property: it cannot.
        let can = dev.get_property::<bool>("ChargeThresholdSupported").await.unwrap_or(false);
        let on = dev.get_property::<bool>("ChargeThresholdEnabled").await.unwrap_or(false);
        drop(dev);
        return Ok(Some(Word { path, can, on }));
    }
    Ok(None)
}

async fn enable_on(conn: &Connection, path: &str, on: bool) -> zbus::Result<()> {
    device(conn, path).await?.call_method("EnableChargeThreshold", &(on,)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::sync::Arc;

    /// A made-up battery folder, as the kernel shows one.
    struct Battery(PathBuf);

    impl Battery {
        fn new(tag: &str, name: &str, files: &[(&str, &str)]) -> Battery {
            let dir = std::env::temp_dir()
                .join(format!("charge-limit-{}-{tag}", std::process::id()))
                .join(name);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            for (file, text) in files {
                std::fs::write(dir.join(file), text).unwrap();
            }
            Battery(dir)
        }
    }

    impl Drop for Battery {
        fn drop(&mut self) {
            if let Some(parent) = self.0.parent() {
                let _ = std::fs::remove_dir_all(parent);
            }
        }
    }

    #[test]
    fn charge_types_say_whether_long_life_is_in_use() {
        assert_eq!(types_said("[Standard] Long_Life\n"), Said::Types { long_life: false });
        assert_eq!(types_said("Standard [Long_Life]\n"), Said::Types { long_life: true });
        assert_eq!(
            types_said("Trickle Fast [Standard] Adaptive Custom Long_Life"),
            Said::Types { long_life: false }
        );
        // No long life on offer: these types say nothing about a limit.
        assert_eq!(types_said("[Standard] Fast Adaptive"), Said::Nothing);
        assert_eq!(types_said(""), Said::Nothing);
    }

    #[test]
    fn a_threshold_under_100_holds_the_battery() {
        assert_eq!(held(Said::Threshold(80)), Some(true));
        assert_eq!(held(Said::Threshold(60)), Some(true));
        assert_eq!(held(Said::Threshold(100)), Some(false));
        // Some drivers say 0 for "no limit".
        assert_eq!(held(Said::Threshold(0)), Some(false));
        assert_eq!(held(Said::Nothing), None);
    }

    #[test]
    fn the_battery_folder_is_read_threshold_first() {
        let lenovo = Battery::new("read", "BAT1", &[("charge_types", "[Standard] Long_Life\n")]);
        assert_eq!(said(&lenovo.0), Said::Types { long_life: false });
        let thinkpad = Battery::new("read2", "BAT0", &[("charge_control_end_threshold", "80\n")]);
        assert_eq!(said(&thinkpad.0), Said::Threshold(80));
        // A Dell has both: the threshold is what holds it.
        let dell = Battery::new(
            "read3",
            "BAT0",
            &[("charge_control_end_threshold", "90\n"), ("charge_types", "[Custom] Standard Long_Life\n")],
        );
        assert_eq!(said(&dell.0), Said::Threshold(90));
        let mouse = Battery::new("read4", "hidpp_battery_3", &[("capacity", "60\n")]);
        assert_eq!(said(&mouse.0), Said::Nothing);
    }

    #[test]
    fn the_switch_shows_only_where_it_can_be_set() {
        // Max's Lenovo: charge types, UPower can.
        assert_eq!(shown(Said::Types { long_life: false }, false, Some(false)), Some(false));
        assert_eq!(shown(Said::Types { long_life: true }, false, Some(false)), Some(true));
        // The same with no UPower: nothing here can set it.
        assert_eq!(shown(Said::Types { long_life: false }, false, None), None);
        // A ThinkPad: UPower cannot (no CHARGE_LIMIT), the file is ours.
        assert_eq!(shown(Said::Threshold(100), true, None), Some(false));
        assert_eq!(shown(Said::Threshold(80), true, None), Some(true));
        // Its file not ours and no UPower: no switch.
        assert_eq!(shown(Said::Threshold(80), false, None), None);
        // A limit set elsewhere shows as it is, whatever UPower thinks.
        assert_eq!(shown(Said::Threshold(80), false, Some(false)), Some(true));
        // A battery that says nothing: UPower's word.
        assert_eq!(shown(Said::Nothing, false, Some(true)), Some(true));
        assert_eq!(shown(Said::Nothing, false, None), None);
    }

    #[test]
    fn a_device_is_known_by_its_kernel_name() {
        assert!(names_it("BAT1", "BAT1"));
        assert!(names_it("/sys/devices/LNXSYSTM:00/PNP0C0A:00/power_supply/BAT1", "BAT1"));
        assert!(!names_it("BAT10", "BAT1"));
        assert!(!names_it("hidpp_battery_3", "BAT1"));
    }

    #[test]
    fn a_threshold_battery_without_upower_writes_its_file() {
        // No bus at all, so no UPower: the file is written as before.
        TEST_BUS.with(|b| *b.borrow_mut() = Some("unix:path=/nonexistent/charge-limit-bus".into()));
        forget();
        let thinkpad = Battery::new("file", "BATTHRESH", &[("charge_control_end_threshold", "100")]);
        assert_eq!(read(&thinkpad.0), Some(false));
        assert!(set(&thinkpad.0, true));
        assert_eq!(std::fs::read_to_string(thinkpad.0.join("charge_control_end_threshold")).unwrap(), "80");
        assert_eq!(read(&thinkpad.0), Some(true));
        assert!(set(&thinkpad.0, false));
        assert_eq!(std::fs::read_to_string(thinkpad.0.join("charge_control_end_threshold")).unwrap(), "100");
        TEST_BUS.with(|b| *b.borrow_mut() = None);
        forget();
    }

    // ---- a made-up UPower on a private bus (`dbus-daemon` on PATH, else skipped).
    // The policy must let everything be received too: without that the bus
    // never answered the connection's hello (2026-12-05).

    struct Bus {
        child: Child,
        address: String,
    }

    impl Bus {
        fn up() -> Option<Bus> {
            let config = std::env::temp_dir().join(format!("charge-limit-bus-{}.conf", std::process::id()));
            std::fs::write(
                &config,
                "<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><policy context=\"default\">\
                 <allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/><allow own=\"*\"/>\
                 </policy></busconfig>",
            )
            .ok()?;
            let mut child = Command::new("dbus-daemon")
                .arg(format!("--config-file={}", config.display()))
                .args(["--nofork", "--nopidfile", "--print-address"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let mut address = String::new();
            BufReader::new(child.stdout.take()?).read_line(&mut address).ok()?;
            Some(Bus { child, address: address.trim().to_owned() })
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    struct FakeUpower {
        devices: Vec<OwnedObjectPath>,
    }

    #[zbus::interface(name = "org.freedesktop.UPower")]
    impl FakeUpower {
        fn enumerate_devices(&self) -> Vec<OwnedObjectPath> {
            self.devices.clone()
        }
    }

    /// A battery as UPower shows it; enabling writes the made-up kernel file as
    /// `ideapad_laptop` would, unless `deaf` (UPower's quiet failure).
    struct FakeDevice {
        native: String,
        can: bool,
        on: Arc<Mutex<bool>>,
        types: Option<PathBuf>,
        deaf: bool,
    }

    #[zbus::interface(name = "org.freedesktop.UPower.Device")]
    impl FakeDevice {
        #[zbus(property)]
        fn native_path(&self) -> String {
            self.native.clone()
        }
        #[zbus(property)]
        fn charge_threshold_supported(&self) -> bool {
            self.can
        }
        #[zbus(property)]
        fn charge_threshold_enabled(&self) -> bool {
            *self.on.lock().unwrap()
        }
        fn enable_charge_threshold(&mut self, enabled: bool) -> zbus::fdo::Result<()> {
            if !self.can {
                return Err(zbus::fdo::Error::Failed("setting battery charge thresholds is unsupported".into()));
            }
            *self.on.lock().unwrap() = enabled;
            if let (Some(types), false) = (&self.types, self.deaf) {
                let text = if enabled { "Standard [Long_Life]\n" } else { "[Standard] Long_Life\n" };
                std::fs::write(types, text).unwrap();
            }
            Ok(())
        }
    }

    /// Serve a made-up UPower with these devices on `address`, on a thread of its
    /// own, until the bus goes.
    fn serve(address: String, devices: Vec<(&'static str, FakeDevice)>) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            runtime.block_on(async move {
                let paths = devices
                    .iter()
                    .map(|(path, _)| OwnedObjectPath::try_from(*path).unwrap())
                    .collect();
                let conn = zbus::connection::Builder::address(address.as_str())
                    .unwrap()
                    .build()
                    .await
                    .unwrap();
                conn.object_server().at(UPOWER_PATH, FakeUpower { devices: paths }).await.unwrap();
                for (path, device) in devices {
                    conn.object_server().at(path, device).await.unwrap();
                }
                conn.request_name(UPOWER).await.unwrap();
                tx.send(()).unwrap();
                std::future::pending::<()>().await;
            });
        });
        rx.recv_timeout(Duration::from_secs(5)).expect("the made-up UPower came up");
    }

    #[test]
    fn a_lenovo_is_held_through_upower_and_read_back() {
        let Some(bus) = Bus::up() else {
            eprintln!("no dbus-daemon on PATH: skipped");
            return;
        };
        let lenovo = Battery::new("lenovo", "BATLENOVO", &[("charge_types", "[Standard] Long_Life\n")]);
        let mouse = Battery::new("mouse", "hidpp_battery_9", &[("capacity", "60\n")]);
        let on = Arc::new(Mutex::new(false));
        serve(
            bus.address.clone(),
            vec![
                (
                    "/org/freedesktop/UPower/devices/battery_hidpp_battery_9",
                    FakeDevice {
                        native: "hidpp_battery_9".into(),
                        can: false,
                        on: Arc::new(Mutex::new(false)),
                        types: None,
                        deaf: false,
                    },
                ),
                (
                    "/org/freedesktop/UPower/devices/battery_BATLENOVO",
                    FakeDevice {
                        native: "BATLENOVO".into(),
                        can: true,
                        on: on.clone(),
                        types: Some(lenovo.0.join("charge_types")),
                        deaf: false,
                    },
                ),
            ],
        );
        TEST_BUS.with(|b| *b.borrow_mut() = Some(bus.address.clone()));
        forget();

        // The names and the call, as UPower has them.
        let found = ask(async { word_on(&system().await?, "BATLENOVO").await }).unwrap();
        assert_eq!(
            found,
            Some(Word { path: "/org/freedesktop/UPower/devices/battery_BATLENOVO".into(), can: true, on: false })
        );
        assert_eq!(ask(async { word_on(&system().await?, "BATNONE").await }).unwrap(), None);

        // The switch shows, off; on holds the battery; off lets it fill.
        assert_eq!(read(&lenovo.0), Some(false));
        assert!(set(&lenovo.0, true));
        assert!(*on.lock().unwrap());
        assert_eq!(read(&lenovo.0), Some(true));
        assert!(set(&lenovo.0, false));
        assert!(!*on.lock().unwrap());
        assert_eq!(read(&lenovo.0), Some(false));

        // A mouse UPower cannot hold, and whose folder says nothing: no switch.
        assert_eq!(read(&mouse.0), None);
        assert!(!set(&mouse.0, true));

        TEST_BUS.with(|b| *b.borrow_mut() = None);
        forget();
    }

    #[test]
    fn upowers_yes_is_not_taken_on_its_word() {
        let Some(bus) = Bus::up() else {
            eprintln!("no dbus-daemon on PATH: skipped");
            return;
        };
        let lenovo = Battery::new("deaf", "BATDEAF", &[("charge_types", "[Standard] Long_Life\n")]);
        serve(
            bus.address.clone(),
            vec![(
                "/org/freedesktop/UPower/devices/battery_BATDEAF",
                FakeDevice {
                    native: "BATDEAF".into(),
                    can: true,
                    on: Arc::new(Mutex::new(false)),
                    types: Some(lenovo.0.join("charge_types")),
                    deaf: true,
                },
            )],
        );
        TEST_BUS.with(|b| *b.borrow_mut() = Some(bus.address.clone()));
        forget();
        // UPower says yes and the firmware did nothing: not done, and the switch
        // shows the battery as it is.
        assert!(!set(&lenovo.0, true));
        assert_eq!(read(&lenovo.0), Some(false));
        TEST_BUS.with(|b| *b.borrow_mut() = None);
        forget();
    }
}

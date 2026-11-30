//! AN APP CLOSED FOR MEMORY — the one the gear says (`moments.rs`, the study's
//! "What only Golem would show"): when memory runs out, systemd-oomd (Golem's
//! `configuration.nix`, kill at 80 % pressure) or the kernel closes the
//! greediest app and its window just disappears, which reads as a crash. The
//! owner's systemd marks the app's unit `oom-kill` when that happens — oomd's
//! kills and the kernel's alike — and says so on the session bus; this watch
//! hears it (a `PropertiesChanged` of a unit's `Result`, after `Subscribe`) and
//! tells the loop which app it was. The system journal would say it too, but
//! the owner cannot read this boot's.
//!
//! Told by the bus, never asked: asleep on its stream at rest. A unit of the
//! dock's own launching is `golem-app-<slug>-<nonce>.scope` (`launch.rs`); one
//! of uwsm's `app-<desktop>-<id>@<n>.service`; the app's name is made from it
//! (`app_of`).

use futures_util::StreamExt;
use std::collections::HashMap;
use std::time::Duration;
use tracing::{debug, info, warn};
use zbus::zvariant::OwnedValue;
use zbus::{Connection, MatchRule, MessageStream, Proxy};

const SYSTEMD: &str = "org.freedesktop.systemd1";
const PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";
const PROPS: &str = "org.freedesktop.DBus.Properties";
/// Again after the bus went away (a restarted user manager).
const AGAIN: Duration = Duration::from_secs(5);

/// Starts the watch on a thread of its own; each app closed for memory is sent
/// to the loop as its name. Nothing under a rig (its bus is not the owner's).
pub(crate) fn spawn(closed: calloop::channel::Sender<String>) {
    if crate::palette::rig() {
        return;
    }
    let spawned = std::thread::Builder::new().name("oom-watch".into()).spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
            warn!("oom watch: no runtime");
            return;
        };
        rt.block_on(async {
            loop {
                if let Err(e) = watch(&closed).await {
                    debug!("oom watch: {e}; again soon");
                }
                tokio::time::sleep(AGAIN).await;
            }
        });
    });
    if let Err(e) = spawned {
        warn!("oom watch: no thread: {e}");
    }
}

async fn watch(closed: &calloop::channel::Sender<String>) -> zbus::Result<()> {
    let conn = Connection::session().await?;
    // (Listening before the subscription, so nothing between is missed.)
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(SYSTEMD)?
        .interface(PROPS)?
        .member("PropertiesChanged")?
        .path_namespace("/org/freedesktop/systemd1/unit")?
        .build();
    let mut stream = MessageStream::for_match_rule(rule, &conn, Some(64)).await?;
    let manager = Proxy::new(&conn, SYSTEMD, PATH, MANAGER).await?;
    manager.call_method("Subscribe", &()).await?;
    info!("oom watch: listening to the session's units");
    while let Some(msg) = stream.next().await {
        let Ok(msg) = msg else { continue };
        let Ok((iface, changed, _)) = msg.body().deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>() else {
            continue;
        };
        if !matches!(iface.as_str(), "org.freedesktop.systemd1.Scope" | "org.freedesktop.systemd1.Service") {
            continue;
        }
        let killed = changed
            .get("Result")
            .and_then(|v| <&str>::try_from(v).ok())
            .is_some_and(|r| r == "oom-kill");
        if !killed {
            continue;
        }
        let Some(path) = msg.header().path().map(|p| p.to_string()) else { continue };
        // Its name, from its object path (no call made here: the stream must
        // keep being read, and a unit collected at once is gone anyway).
        let id = unescape(path.rsplit('/').next().unwrap_or_default());
        let app = app_of(&id);
        info!("oom watch: {id} closed for memory ({app})");
        if closed.send(app).is_err() {
            return Ok(());
        }
    }
    Ok(())
}

/// systemd's escaping of a unit's object path (`_2d` → `-`, `_2e` → `.`…).
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'_' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The app a unit is, as a person would name it: `golem-app-firefox-1732….scope`
/// → "Firefox", `app-Hyprland-org.gnome.Nautilus@3.service` → "Nautilus",
/// `app-golem-seam-12.scope` → "Seam".
pub(crate) fn app_of(unit: &str) -> String {
    // (uwsm escapes a desktop id's `-` as `\x2d`.)
    let plain = unit.replace("\\x2d", "-");
    let mut s = plain.as_str();
    for end in [".scope", ".service"] {
        s = s.strip_suffix(end).unwrap_or(s);
    }
    let s = s.split('@').next().unwrap_or(s);
    // The dock's `golem-app-<slug>`, uwsm's `app-<compositor>-<desktop id>`.
    let s = if let Some(r) = s.strip_prefix("golem-app-") {
        r
    } else if let Some(r) = s.strip_prefix("app-") {
        r.strip_prefix("Hyprland-").or_else(|| r.strip_prefix("golem-")).unwrap_or(r)
    } else {
        s
    };
    // A trailing number is the launch's, not the app's.
    let s = match s.rsplit_once('-') {
        Some((head, tail)) if !head.is_empty() && tail.chars().all(|c| c.is_ascii_digit() || c.is_ascii_hexdigit()) && tail.len() >= 4 => head,
        _ => s,
    };
    // A reverse-DNS id: its last part.
    let s = if s.matches('.').count() >= 2 { s.rsplit('.').next().unwrap_or(s) } else { s };
    let s = s.trim_matches('-');
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => unit.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_apps_name_is_made_from_its_unit() {
        assert_eq!(app_of("golem-app-firefox-1732000000123.scope"), "Firefox");
        assert_eq!(app_of("app-Hyprland-org.gnome.Nautilus@3.service"), "Nautilus");
        assert_eq!(app_of("app-golem-seam-1234.scope"), "Seam");
        assert_eq!(app_of("golem-oom-test.service"), "Golem-oom-test");
        assert_eq!(app_of("app-studio@abc.service"), "Studio");
        assert_eq!(app_of("app-Hyprland-signal\\x2ddesktop@2.service"), "Signal-desktop");
    }

    #[test]
    fn a_units_path_is_unescaped() {
        assert_eq!(unescape("golem_2dapp_2dfirefox_2d12_2escope"), "golem-app-firefox-12.scope");
    }
}

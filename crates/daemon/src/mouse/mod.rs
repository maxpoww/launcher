//! THE MOUSE (Max, 2026-12-03, a new MX Master 4: "i want a Controls of
//! mouse… and i want all the configurations"): Controls → Mouse, and a worker
//! that speaks the mouse's own protocol.
//!
//! - `hidpp.rs` — HID++ 2.0 as bytes (pure, tested).
//! - `device.rs` — the worker: finds Logitech mice on `/dev/hidraw*` (the
//!   kernel says when one comes: `usb_watch::listen_hidraw`), learns what each
//!   can do, puts the owner's choices on it every time it comes (a mouse
//!   forgets them when it sleeps away or is turned off), and hears its
//!   diverted buttons, its gesture button's movement and its thumb wheel.
//! - `actions.rs` — what a button can do: a closed list, Golem's own ways.
//! - `page.rs` — Controls → Mouse.
//!
//! A mouse the dock cannot speak to (no HID++, or the node not ours to open:
//! Golem's `desktop/mice.nix` hands Logitech's nodes to the seat's owner) still
//! has the compositor's half of the page: speed, acceleration, the wheel's
//! direction and speed.

pub(crate) mod actions;
pub(crate) mod device;
pub(crate) mod hidpp;
pub(crate) mod page;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// THE OWNER'S CHOICES for the mice (`settings.json` → `mouse`). Absent =
/// as made, not written.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct MouseChoice {
    /// The wheel's direction (the compositor's `natural_scroll`, for the
    /// mice by name; the touchpad has its own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub natural: Option<bool>,
    /// How far a notch of the wheel scrolls (the compositor's
    /// `scroll_factor`, 1 = as made).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll: Option<f64>,
    /// The pointer's acceleration: "adaptive" (as made) or "flat".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accel: Option<String>,
    /// What each mouse model was given, by its name as it says it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub devices: BTreeMap<String, DeviceChoice>,
}

impl MouseChoice {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Whether the compositor has anything of this to be told.
    pub(crate) fn has_compositor_part(&self) -> bool {
        self.natural.is_some() || self.scroll.is_some() || self.accel.is_some()
    }
}

/// One model's choices (its own protocol: HID++).
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DeviceChoice {
    /// The sensor's resolution (dots per inch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dpi: Option<u16>,
    /// The wheel: "smart" (SmartShift), "ratchet" (click by click), "free".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wheel: Option<String>,
    /// How fast the wheel is turned before SmartShift frees it (1..=50).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shift_at: Option<u8>,
    /// How hard the wheel's clicks are (1..=100), where the wheel can say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub torque: Option<u8>,
    /// What the thumb wheel does: "scroll" (sideways, as made), "desks",
    /// "volume", "zoom", "tabs".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumb: Option<String>,
    /// The thumb wheel turned the other way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumb_reversed: Option<bool>,
    /// How strong the mouse's haptic feedback is (0 = off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub haptic: Option<u8>,
    /// Golem's moments felt in the hand (a gesture done, a desk changed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub haptic_moments: Option<bool>,
    /// How hard the haptic panel must be pressed (the mouse's own units).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub force: Option<u16>,
    /// A button (its control id, "0x00C3") → an action's id
    /// ([`actions::ACTIONS`]); absent = as made.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub buttons: BTreeMap<String, String>,
    /// The gesture button's ways ("click", "up", "down", "left", "right") →
    /// an action's id; absent = Golem's ([`GESTURE_DEFAULTS`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub gestures: BTreeMap<String, String>,
}

/// The gesture button's ways, as Golem gives them: a click and up show the
/// overview, sideways the desks beside, down the launcher.
pub(crate) const GESTURE_WAYS: [(&str, &str, &str); 5] = [
    ("click", "Click", "overview"),
    // (A way, not the verb "Up" the catalogues have: `trc`.)
    ("up", "Up|way", "overview"),
    ("down", "Down", "launcher"),
    ("left", "Left", "desk-prev"),
    ("right", "Right", "desk-next"),
];

/// A control's key in [`DeviceChoice::buttons`].
pub(crate) fn cid_key(cid: u16) -> String {
    format!("0x{cid:04X}")
}

impl DeviceChoice {
    /// The action given to a control (its id), if any.
    pub(crate) fn button(&self, cid: u16) -> Option<&str> {
        self.buttons.get(&cid_key(cid)).map(String::as_str)
    }

    /// The action for a gesture way (the owner's, else Golem's).
    pub(crate) fn gesture(&self, way: &str) -> &str {
        self.gestures
            .get(way)
            .map(String::as_str)
            .or_else(|| GESTURE_WAYS.iter().find(|w| w.0 == way).map(|w| w.2))
            .unwrap_or("nothing")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_made_is_not_written() {
        let s = serde_json::to_string(&MouseChoice::default()).unwrap();
        assert_eq!(s, "{}");
        let mut c = MouseChoice::default();
        c.devices.entry("MX Master 4".into()).or_default().buttons.insert(cid_key(0xC3), "gestures".into());
        let s = serde_json::to_string(&c).unwrap();
        assert_eq!(s, r#"{"devices":{"MX Master 4":{"buttons":{"0x00C3":"gestures"}}}}"#);
        let back: MouseChoice = serde_json::from_str(&s).unwrap();
        assert_eq!(back.devices["MX Master 4"].button(0xC3), Some("gestures"));
        assert_eq!(back.devices["MX Master 4"].gesture("left"), "desk-prev");
    }
}

//! WHAT A SOUND DEVICE IS — the kind of an output or a microphone, read from
//! a `pw-dump` (the study "Bluetooth in Standard", 2026-11-28: the lists said
//! "sof-hda-dsp Speaker" and showed three HDMI outputs with nothing plugged).
//!
//! A node's kind comes from its device (Bluetooth, USB) or, for the
//! computer's own card, from the ROUTE it plays through: ALSA's card profile
//! puts each node on one "card.profile.device", and the device's routes say
//! which of them carry it, what port it is ("port.type": speaker, headphones,
//! hdmi, mic) and whether something is plugged in ("available": "no" for a
//! screen output with no screen, a jack with nothing in it; "unknown" for a
//! built-in speaker or mic, which cannot be unplugged).
//!
//! Pure over the dump's JSON, so the dock (its Controls lists) and the
//! engine (the inventory) read the same thing.

use serde_json::Value;

/// What one node is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundFacts {
    /// "speaker", "headphones", "screen", "bluetooth", "usb", "mic",
    /// "headset-mic", "headset", "other".
    pub kind: &'static str,
    /// False when its port says nothing is plugged in.
    pub plugged: bool,
    /// A screen output's number ("[Out] HDMI2" → 2).
    pub screen: Option<u8>,
}

/// The facts of `node` (one object of the dump), looking up its device among
/// `objects`.
pub fn facts(objects: &[Value], node: &Value) -> SoundFacts {
    let props = &node["info"]["props"];
    let class = props["media.class"].as_str().unwrap_or_default();
    let input = class.starts_with("Audio/Source");
    let name = props["node.name"].as_str().unwrap_or_default();
    let device = props["device.id"].as_u64().and_then(|id| {
        objects
            .iter()
            .find(|o| o["id"].as_u64() == Some(id) && o["type"].as_str().is_some_and(|t| t.ends_with("Device")))
    });
    let dprops = device.map(|d| &d["info"]["props"]);
    let api = props["device.api"]
        .as_str()
        .or_else(|| dprops.and_then(|p| p["device.api"].as_str()))
        .unwrap_or_default();
    if api == "bluez5" || name.starts_with("bluez_") {
        return SoundFacts { kind: if input { "headset" } else { "bluetooth" }, plugged: true, screen: None };
    }
    let bus = props["device.bus"].as_str().or_else(|| dprops.and_then(|p| p["device.bus"].as_str()));
    if bus == Some("usb") {
        return SoundFacts { kind: "usb", plugged: true, screen: None };
    }
    let route = device.and_then(|d| route_of(d, props["card.profile.device"].as_u64(), input));
    let Some(route) = route else {
        return SoundFacts { kind: "other", plugged: true, screen: None };
    };
    let available = route["available"].as_str().unwrap_or("unknown");
    let port = info_value(route, "port.type").unwrap_or_default();
    let route_name = route["name"].as_str().unwrap_or_default();
    let kind = match (input, port.as_str()) {
        (false, "hdmi" | "displayport") => "screen",
        (false, "speaker") => "speaker",
        (false, "headphones" | "headset") => "headphones",
        (true, "mic" | "headset" | "headphones") if available == "unknown" => "mic",
        (true, "mic" | "headset" | "headphones") => "headset-mic",
        _ if route_name.contains("HDMI") || route_name.contains("DisplayPort") => "screen",
        _ => "other",
    };
    SoundFacts {
        kind,
        plugged: available != "no",
        screen: if kind == "screen" { screen_number(route_name) } else { None },
    }
}

/// The device's route that carries this node: its `EnumRoute` entry (the
/// one with "available") whose devices hold the node's card.profile.device,
/// in the node's direction.
fn route_of(device: &Value, profile_device: Option<u64>, input: bool) -> Option<&Value> {
    let want = profile_device?;
    let dir = if input { "Input" } else { "Output" };
    let params = &device["info"]["params"];
    let carries = |r: &&Value| {
        r["direction"].as_str() == Some(dir)
            && (r["devices"].as_array().is_some_and(|d| d.iter().any(|x| x.as_u64() == Some(want)))
                || r["device"].as_u64() == Some(want))
    };
    // The route in use for that device first (it has the live availability),
    // then any that can carry it.
    params["Route"]
        .as_array()
        .and_then(|a| a.iter().find(|r| r["device"].as_u64() == Some(want) && r["direction"].as_str() == Some(dir)))
        .filter(|r| r["available"].is_string() && info_value(r, "port.type").is_some())
        .or_else(|| params["EnumRoute"].as_array().and_then(|a| a.iter().find(carries)))
}

/// A value in a route's `info`: `[count, key, value, key, value, …]`.
fn info_value(route: &Value, key: &str) -> Option<String> {
    let info = route["info"].as_array()?;
    let mut it = info.iter().skip(1);
    while let Some(k) = it.next() {
        let v = it.next()?;
        if k.as_str() == Some(key) {
            return v.as_str().map(str::to_owned);
        }
    }
    None
}

/// "[Out] HDMI2" → 2.
fn screen_number(route_name: &str) -> Option<u8> {
    let digits: String = route_name.chars().rev().take_while(char::is_ascii_digit).collect::<Vec<_>>().into_iter().rev().collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The dev box's card as `pw-dump` showed it on 2026-11-28 (trimmed).
    fn dump() -> Vec<Value> {
        let route = |index: u64, name: &str, dir: &str, avail: &str, port: &str| {
            json!({ "index": index, "name": name, "direction": dir, "available": avail, "devices": [index],
                    "info": [2, "port.type", port, "device.icon_name", "x"] })
        };
        vec![
            json!({ "id": 48, "type": "PipeWire:Interface:Device",
                    "info": { "props": { "device.api": "alsa", "device.bus": "pci" },
                              "params": { "EnumRoute": [
                                  route(0, "[Out] HDMI3", "Output", "no", "hdmi"),
                                  route(2, "[Out] HDMI1", "Output", "yes", "hdmi"),
                                  route(3, "[Out] Speaker", "Output", "unknown", "speaker"),
                                  route(4, "[In] Mic2", "Input", "no", "mic"),
                                  route(5, "[In] Mic1", "Input", "unknown", "mic"),
                                  route(6, "[Out] Headphones", "Output", "yes", "headphones"),
                              ] } } }),
            json!({ "id": 53, "type": "PipeWire:Interface:Node", "info": { "props": {
                    "media.class": "Audio/Sink", "node.name": "alsa_output.x.HiFi__HDMI3__sink", "device.id": 48, "card.profile.device": 0 } } }),
            json!({ "id": 55, "type": "PipeWire:Interface:Node", "info": { "props": {
                    "media.class": "Audio/Sink", "node.name": "alsa_output.x.HiFi__HDMI1__sink", "device.id": 48, "card.profile.device": 2 } } }),
            json!({ "id": 56, "type": "PipeWire:Interface:Node", "info": { "props": {
                    "media.class": "Audio/Sink", "node.name": "alsa_output.x.HiFi__Speaker__sink", "device.id": 48, "card.profile.device": 3 } } }),
            json!({ "id": 57, "type": "PipeWire:Interface:Node", "info": { "props": {
                    "media.class": "Audio/Source", "node.name": "alsa_input.x.HiFi__Mic2__source", "device.id": 48, "card.profile.device": 4 } } }),
            json!({ "id": 58, "type": "PipeWire:Interface:Node", "info": { "props": {
                    "media.class": "Audio/Source", "node.name": "alsa_input.x.HiFi__Mic1__source", "device.id": 48, "card.profile.device": 5 } } }),
            json!({ "id": 59, "type": "PipeWire:Interface:Node", "info": { "props": {
                    "media.class": "Audio/Sink", "node.name": "alsa_output.x.HiFi__Headphones__sink", "device.id": 48, "card.profile.device": 6 } } }),
            json!({ "id": 90, "type": "PipeWire:Interface:Node", "info": { "props": {
                    "media.class": "Audio/Sink", "node.name": "bluez_output.38_C4_3A_49_7B_19.1", "device.api": "bluez5" } } }),
            json!({ "id": 91, "type": "PipeWire:Interface:Node", "info": { "props": {
                    "media.class": "Audio/Source", "node.name": "bluez_input.38_C4_3A_49_7B_19", "bluez5.loopback": true } } }),
            json!({ "id": 92, "type": "PipeWire:Interface:Node", "info": { "props": {
                    "media.class": "Audio/Sink", "node.name": "alsa_output.usb-dac", "device.bus": "usb", "device.api": "alsa" } } }),
            json!({ "id": 93, "type": "PipeWire:Interface:Node", "info": { "props": {
                    "media.class": "Audio/Sink", "node.name": "easyeffects_sink" } } }),
        ]
    }

    fn of(id: u64) -> SoundFacts {
        let d = dump();
        let node = d.iter().find(|o| o["id"].as_u64() == Some(id)).cloned().unwrap_or_default();
        facts(&d, &node)
    }

    #[test]
    fn the_computers_own_card_is_read_by_its_routes() {
        assert_eq!(of(56), SoundFacts { kind: "speaker", plugged: true, screen: None });
        assert_eq!(of(59), SoundFacts { kind: "headphones", plugged: true, screen: None });
        assert_eq!(of(58), SoundFacts { kind: "mic", plugged: true, screen: None }, "the built-in mic");
        assert_eq!(of(57), SoundFacts { kind: "headset-mic", plugged: false, screen: None }, "the jack's mic, nothing in it");
    }

    #[test]
    fn a_screen_output_says_whether_a_screen_is_there() {
        assert_eq!(of(53), SoundFacts { kind: "screen", plugged: false, screen: Some(3) });
        assert_eq!(of(55), SoundFacts { kind: "screen", plugged: true, screen: Some(1) });
    }

    #[test]
    fn bluetooth_usb_and_the_rest() {
        assert_eq!(of(90).kind, "bluetooth");
        assert_eq!(of(91).kind, "headset");
        assert_eq!(of(92).kind, "usb");
        assert_eq!(of(93), SoundFacts { kind: "other", plugged: true, screen: None });
    }

    #[test]
    fn route_info_and_numbers() {
        assert_eq!(screen_number("[Out] HDMI12"), Some(12));
        assert_eq!(screen_number("[Out] Speaker"), None);
        let r = json!({ "info": [2, "port.type", "hdmi", "card.profile.port", "3"] });
        assert_eq!(info_value(&r, "port.type").as_deref(), Some("hdmi"));
        assert_eq!(info_value(&r, "nothing"), None);
    }
}

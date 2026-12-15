//! THE NAMES OF SOUND DEVICES (the study "Bluetooth in Standard",
//! 2026-11-28: "This computer's speakers", not "sof-hda-dsp Speaker"; a
//! screen by its own name; no screen outputs listed with nothing plugged in).
//!
//! The kind comes from the engine (`options_engine::sound_kind`): the device
//! and the route a node plays through. Bluetooth and USB devices keep the
//! name they gave themselves (a Bluetooth one's is its alias, which the owner
//! can change on its page).

use crate::i18n::{fill, tr};

/// The words for one output or microphone. `screens` are the names of the
/// screens plugged into this computer other than its own panel (the
/// compositor's outputs): with exactly one screen output and one such
/// screen, the output takes the screen's name.
pub(crate) fn label(kind: &str, description: &str, screen: Option<u8>, screens: &[String], screen_outputs: usize) -> String {
    match kind {
        "speaker" => tr("This computer's speakers").to_owned(),
        "headphones" => tr("Headphones").to_owned(),
        "mic" => tr("This computer's microphone").to_owned(),
        "headset-mic" => tr("Headset microphone").to_owned(),
        "screen" => {
            if screen_outputs == 1 && screens.len() == 1 {
                screens[0].clone()
            } else if let Some(n) = screen {
                fill(tr("Screen {n}"), &[("n", &n)])
            } else {
                tr("Screen").to_owned()
            }
        }
        _ => tidy(description),
    }
}

/// [`label`], knowing the node by its name too: Golem's two outputs at once
/// (`quick::BOTH_NODE`, which Golem's `sound/both.lua` describes as "Both")
/// are said in the shell's language, not as a device's own words.
pub(crate) fn label_of(node: &str, kind: &str, description: &str, screen: Option<u8>, screens: &[String], screen_outputs: usize) -> String {
    if node == crate::quick::BOTH_NODE {
        return crate::i18n::trc("Both|the two sound outputs playing together").to_owned();
    }
    label(kind, description, screen, screens, screen_outputs)
}

/// A device's own name without what its driver puts in front of it, and
/// without "- Find My" (AirPods add it to the name they give).
pub(crate) fn tidy(description: &str) -> String {
    let s = description.trim();
    let s = s.strip_suffix(" - Find My").unwrap_or(s);
    s.to_owned()
}

/// The symbol for a Bluetooth device by BlueZ's own icon name, when it
/// says: headphones or a speaker (the name had been guessed from "pods",
/// "buds", "head", "ear" in it, so "Sony WH-1000XM5" drew a speaker — the
/// round-2 study's R9).
pub(crate) fn bt_glyph(icon: &str) -> Option<&'static str> {
    match icon {
        "audio-headphones" | "audio-headset" => Some(crate::quick::G_HEADPHONES),
        "audio-card" | "audio-speakers" | "multimedia-player" => Some(crate::quick::G_SPEAKER),
        _ => None,
    }
}

/// "bluez_output.38_C4_3A_49_7B_19.1" → "38:C4:3A:49:7B:19".
pub(crate) fn bt_address(node_name: &str) -> Option<String> {
    let rest = node_name.strip_prefix("bluez_output.").or_else(|| node_name.strip_prefix("bluez_input."))?;
    let addr = rest.split('.').next()?.replace('_', ":");
    (addr.len() == 17).then_some(addr)
}

/// The symbol for a kind (the gear box's glyph names).
pub(crate) fn glyph(kind: &str, description: &str) -> &'static str {
    match kind {
        "screen" => crate::quick::G_SCREEN,
        "headphones" | "headset" | "headset-mic" => crate::quick::G_HEADPHONES,
        "mic" => crate::quick::G_MIC,
        "bluetooth" => {
            let d = description.to_lowercase();
            if d.contains("pods") || d.contains("buds") || d.contains("head") || d.contains("ear") {
                crate::quick::G_HEADPHONES
            } else {
                crate::quick::G_SPEAKER
            }
        }
        _ => crate::quick::G_SPEAKER,
    }
}

/// The screens plugged into this computer other than its own panel, by the
/// name the compositor has for them (make and model).
pub(crate) fn external_screens(outputs: &smithay_client_toolkit::output::OutputState) -> Vec<String> {
    outputs
        .outputs()
        .filter_map(|o| outputs.info(&o))
        .filter(|i| {
            let n = i.name.as_deref().unwrap_or_default();
            !(n.starts_with("eDP") || n.starts_with("LVDS") || n.starts_with("DSI"))
        })
        .map(|i| {
            let model = i.model.trim();
            let make = i.make.trim();
            if !model.is_empty() && model != "Unknown" {
                model.to_owned()
            } else if !make.is_empty() && make != "Unknown" {
                make.to_owned()
            } else {
                i.description.clone().unwrap_or_else(|| tr("Screen").to_owned())
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_computers_own_parts_are_said_plainly() {
        assert_eq!(label("speaker", "sof-hda-dsp Speaker", None, &[], 0), "This computer's speakers");
        assert_eq!(label("mic", "sof-hda-dsp Digital Microphone", None, &[], 0), "This computer's microphone");
        assert_eq!(label("headphones", "sof-hda-dsp Headphones", None, &[], 0), "Headphones");
    }

    #[test]
    fn a_screen_takes_its_own_name_when_it_is_the_only_one() {
        let tv = vec!["LG TV SSCR2".to_owned()];
        assert_eq!(label("screen", "sof-hda-dsp HDMI / DisplayPort 1 Output", Some(1), &tv, 1), "LG TV SSCR2");
        assert_eq!(label("screen", "x", Some(2), &tv, 2), "Screen 2", "two screen outputs: which one is not known");
        assert_eq!(label("screen", "x", None, &[], 1), "Screen");
    }

    #[test]
    fn bluetooth_outputs_take_bluez_s_icon() {
        assert_eq!(bt_glyph("audio-headphones"), Some(crate::quick::G_HEADPHONES), "Sony WH-1000XM5 is headphones");
        assert_eq!(bt_glyph("audio-card"), Some(crate::quick::G_SPEAKER), "the JBL");
        assert_eq!(bt_glyph(""), None, "no icon: the name decides");
        assert_eq!(bt_address("bluez_output.38_C4_3A_49_7B_19.1").as_deref(), Some("38:C4:3A:49:7B:19"));
        assert_eq!(bt_address("alsa_output.pci-0000_00_1f.3.HiFi__Speaker__sink"), None);
    }

    #[test]
    fn devices_keep_their_own_names() {
        assert_eq!(label("bluetooth", "AirPods Pro - Find My", None, &[], 0), "AirPods Pro");
        assert_eq!(label("usb", "  USB Audio  ", None, &[], 0), "USB Audio");
        assert_eq!(tidy("Max's JBL Clip 5"), "Max's JBL Clip 5");
    }
}

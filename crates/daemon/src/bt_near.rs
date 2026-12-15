//! AIRPODS NEARBY (the round-2 study's I3, Max 2026-11-29: "build it"): the
//! case opened near the computer is seen WITHOUT a search, and the bar's
//! Bluetooth symbol and the Bluetooth page say so — quietly: nothing pops up.
//!
//! How: a BlueZ advertisement monitor (`org.bluez.AdvertisementMonitor1`,
//! "or_patterns") for Apple's proximity-pairing advert — manufacturer data
//! 0x004C starting 0x07, what AirPods and Beats send while their case is open
//! or they are out of it. PASSIVE: nothing is sent, unlike a search (a
//! search dropped the AirPods ~1.5 s in, round 1). This chip filters in
//! software (`SupportedFeatures` empty), so the worker keeps the watch only
//! while no Bluetooth headphones or speaker is connected (`bt_reach`): it
//! never shares the radio with sound.
//!
//! The advert's address is a private one that changes, so it is matched to a
//! paired device by its MODEL: the advert's two model bytes are the product id
//! in the paired device's Modalias (Max's AirPods Pro 2: `24 20` ↔ `p2024`,
//! seen 2026-11-29). The layout, from that capture and LibrePods' notes:
//! `07 19 <prefix> <model lo> <model hi> <status> <buds> <flags|case>
//! <lid> <colour> …` — each battery a nibble in tens (0xF unknown).

use zbus::zvariant::OwnedObjectPath;

/// Where the monitor lives on our connection (its ObjectManager root).
pub(crate) const ROOT: &str = "/golem/near";
const MONITOR: &str = "/golem/near/m0";

/// What an advert says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Advert {
    /// The product id, as in a Modalias's `p….`.
    pub(crate) model: u16,
    /// The two buds' batteries, 0–100 (no left/right: which nibble is which
    /// bud depends on the primary bud, and a figure for each is enough).
    pub(crate) buds: [Option<u8>; 2],
    pub(crate) case: Option<u8>,
}

/// The advert in Apple's manufacturer data (company 0x004C), if it is a
/// proximity-pairing one.
pub(crate) fn decode(md: &[u8]) -> Option<Advert> {
    if md.len() < 9 || md[0] != 0x07 {
        return None;
    }
    let tens = |n: u8| (n <= 10).then_some(n * 10);
    Some(Advert {
        model: u16::from(md[4]) << 8 | u16::from(md[3]),
        buds: [tens(md[6] >> 4), tens(md[6] & 0x0f)],
        case: tens(md[7] & 0x0f),
    })
}

/// The product id in a Modalias ("bluetooth:v004Cp2024d0429" → 0x2024).
pub(crate) fn product(modalias: &str) -> Option<u16> {
    let p = modalias.split_once('p')?.1;
    u16::from_str_radix(p.get(..4)?, 16).ok()
}

/// A name for a model no paired device has (the paired one's own name is
/// used otherwise).
pub(crate) fn model_name(model: u16) -> &'static str {
    match model {
        0x2002 | 0x200f | 0x2013 | 0x2019 | 0x201b => "AirPods",
        0x200e | 0x2014 | 0x2024 => "AirPods Pro",
        0x200a | 0x201f => "AirPods Max",
        // (Not a model's name: said in the shell's language.)
        _ => crate::i18n::tr("Headphones"),
    }
}

/// The batteries in words: "Buds 100 %", "Buds 90 % and 100 %", then
/// "Case 40 %" when the case tells.
pub(crate) fn batteries(a: &Advert) -> String {
    let fill = crate::i18n::fill;
    let tr = crate::i18n::tr;
    let mut parts = Vec::new();
    match a.buds {
        [Some(x), Some(y)] if x == y => parts.push(fill(tr("Buds {pct} %"), &[("pct", &x)])),
        [Some(x), Some(y)] => parts.push(fill(tr("Buds {a} % and {b} %"), &[("a", &x.min(y)), ("b", &x.max(y))])),
        [Some(x), None] | [None, Some(x)] => parts.push(fill(tr("Buds {pct} %"), &[("pct", &x)])),
        [None, None] => {}
    }
    if let Some(c) = a.case {
        parts.push(fill(tr("Case {pct} %"), &[("pct", &c)]));
    }
    parts.join(" · ")
}

/// The monitor's side of the bus: BlueZ calls it, it tells the worker.
pub(crate) enum Seen {
    Found(String),
    Lost(String),
}

struct Monitor {
    tx: tokio::sync::mpsc::UnboundedSender<Seen>,
}

#[zbus::interface(name = "org.bluez.AdvertisementMonitor1")]
impl Monitor {
    fn release(&self) {}
    fn activate(&self) {}
    fn device_found(&self, device: OwnedObjectPath) {
        let _ = self.tx.send(Seen::Found(device.as_str().to_owned()));
    }
    fn device_lost(&self, device: OwnedObjectPath) {
        let _ = self.tx.send(Seen::Lost(device.as_str().to_owned()));
    }
    #[zbus(property, name = "Type")]
    fn kind(&self) -> String {
        "or_patterns".into()
    }
    #[zbus(property)]
    fn patterns(&self) -> Vec<(u8, u8, Vec<u8>)> {
        vec![(0, 0xff, vec![0x4c, 0x00, 0x07])]
    }
    /// Close by (a case opened beside the computer, not one across the
    /// room): found over -70 dBm for a second, lost under -85 for 10 s.
    #[zbus(property, name = "RSSIHighThreshold")]
    fn rssi_high(&self) -> i16 {
        -70
    }
    #[zbus(property, name = "RSSIHighTimeout")]
    fn rssi_high_timeout(&self) -> u16 {
        1
    }
    #[zbus(property, name = "RSSILowThreshold")]
    fn rssi_low(&self) -> i16 {
        -85
    }
    #[zbus(property, name = "RSSILowTimeout")]
    fn rssi_low_timeout(&self) -> u16 {
        10
    }
}

/// Puts the monitor's objects on the connection (once a connection).
pub(crate) async fn serve(conn: &zbus::Connection, tx: tokio::sync::mpsc::UnboundedSender<Seen>) -> zbus::Result<()> {
    let server = conn.object_server();
    server.at(ROOT, zbus::fdo::ObjectManager).await?;
    server.at(MONITOR, Monitor { tx }).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Max's AirPods Pro 2 in his ears, case away (2026-11-29, 16:24).
    const IN_EARS: [u8; 27] = [
        7, 25, 1, 36, 32, 1, 170, 143, 17, 0, 5, 88, 194, 120, 45, 29, 58, 82, 46, 76, 164, 56, 82, 175, 110, 219, 105,
    ];

    #[test]
    fn max_airpods_advert_reads() {
        let a = decode(&IN_EARS).unwrap();
        assert_eq!(a.model, 0x2024);
        assert_eq!(a.buds, [Some(100), Some(100)]);
        assert_eq!(a.case, None, "0xF: the case does not tell");
    }

    #[test]
    fn model_matches_the_paired_devices_modalias() {
        assert_eq!(product("bluetooth:v004Cp2024d0429"), Some(0x2024));
        assert_eq!(product("usb:v1D6Bp0246d0554"), Some(0x0246));
        assert_eq!(product("nothing"), None);
        assert_eq!(model_name(0x2024), "AirPods Pro");
    }

    #[test]
    fn other_adverts_are_not_read() {
        assert_eq!(decode(&[0x10, 5, 1, 2, 3, 4, 5, 6, 7]), None, "a nearby-info advert");
        assert_eq!(decode(&[7, 25, 1]), None, "cut short");
    }

    #[test]
    fn batteries_in_words() {
        let mut a = decode(&IN_EARS).unwrap();
        assert_eq!(batteries(&a), "Buds 100 %");
        a.buds = [Some(90), Some(100)];
        a.case = Some(40);
        assert_eq!(batteries(&a), "Buds 90 % and 100 % · Case 40 %");
    }
}

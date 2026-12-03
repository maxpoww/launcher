//! HID++ 2.0, LOGITECH'S OWN PROTOCOL, as plain bytes (pure: no device here,
//! every function tested). A request is a report written to the mouse's
//! `/dev/hidrawN`; its answer comes back on the same node with the same
//! feature index, function and software id; a NOTIFICATION (a diverted
//! button, the thumb wheel turning) carries software id 0.
//!
//! The facts are Solaar's (`lib/logitech_receiver/hidpp20.py`, `base.py`,
//! `settings_templates.py`) and the kernel's `hid-logitech-hidpp.c`.

/// The long report: 20 bytes. Every HID++ 2.0 device takes it, a Bluetooth
/// one often takes nothing else, so every request here is long.
pub(crate) const LONG: u8 = 0x11;
/// The short report: 7 bytes (an answer may come short from a receiver).
pub(crate) const SHORT: u8 = 0x10;
pub(crate) const LONG_LEN: usize = 20;
pub(crate) const SHORT_LEN: usize = 7;

/// The device index of a device reached directly (Bluetooth or its own
/// cable). Behind a receiver it is the slot, 1..=6.
pub(crate) const DIRECT: u8 = 0xFF;

/// Our software id (1..=15; 0 is the device's own notifications): an
/// answer to anyone else is not ours. Taken already: 0x01 the kernel driver,
/// 0x02 and 0x0E the `mx4` tool, 0x07 OpenRGB, 0x0A LGSTrayEx, 0x0B Solaar,
/// 0x0D G HUB, 0x0F firmware updates.
pub(crate) const SW_ID: u8 = 0x0C;

/// Whether an answer's device index is the one asked (a device on
/// Bluetooth may answer 0x00 to 0xFF — Solaar's note).
pub(crate) fn same_device(asked: u8, answered: u8) -> bool {
    answered == asked || (asked == DIRECT && answered == 0)
}

/// HID++ 2.0 feature ids (the device lists which it has; each gets an index).
pub(crate) mod feature {
    pub(crate) const DEVICE_NAME: u16 = 0x0005;
    pub(crate) const REPROG_CONTROLS_V4: u16 = 0x1B04;
    pub(crate) const HAPTIC: u16 = 0x19B0;
    pub(crate) const FORCE_BUTTON: u16 = 0x19C0;
    pub(crate) const SMART_SHIFT: u16 = 0x2110;
    pub(crate) const SMART_SHIFT_ENHANCED: u16 = 0x2111;
    pub(crate) const HIRES_WHEEL: u16 = 0x2121;
    pub(crate) const THUMB_WHEEL: u16 = 0x2150;
    pub(crate) const ADJUSTABLE_DPI: u16 = 0x2201;
}

/// A request: feature index, function (0..=15), parameters (up to 16).
pub(crate) fn request(device: u8, index: u8, function: u8, params: &[u8]) -> [u8; LONG_LEN] {
    let mut r = [0u8; LONG_LEN];
    r[0] = LONG;
    r[1] = device;
    r[2] = index;
    r[3] = (function << 4) | SW_ID;
    let n = params.len().min(LONG_LEN - 4);
    r[4..4 + n].copy_from_slice(&params[..n]);
    r
}

/// What came back on the node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Report {
    /// An answer to a request (ours or another's: see `sw`).
    Answer { device: u8, index: u8, function: u8, sw: u8, data: Vec<u8> },
    /// The device's own word (software id 0): a diverted button, a wheel.
    Event { device: u8, index: u8, function: u8, data: Vec<u8> },
    /// A request refused: the feature index and function asked, the code.
    Error { device: u8, index: u8, function: u8, sw: u8, code: u8 },
    /// Not HID++ (the mouse's ordinary movement report), or too short.
    Other,
}

/// Read one report as it came off the node.
pub(crate) fn parse(raw: &[u8]) -> Report {
    let len = match raw.first() {
        Some(&LONG) => LONG_LEN,
        Some(&SHORT) => SHORT_LEN,
        _ => return Report::Other,
    };
    if raw.len() < len {
        return Report::Other;
    }
    let (device, index) = (raw[1], raw[2]);
    if index == 0xFF {
        // HID++ 2.0 error: FF, the index asked, its function|sw, the code.
        return Report::Error { device, index: raw[3], function: raw[4] >> 4, sw: raw[4] & 0x0F, code: raw[5] };
    }
    if index == 0x8F {
        // HID++ 1.0 error (a receiver's, or a 2.0 device asked a 1.0 way).
        return Report::Error { device, index: raw[3], function: raw[4] >> 4, sw: raw[4] & 0x0F, code: raw[5] };
    }
    let (function, sw) = (raw[3] >> 4, raw[3] & 0x0F);
    let data = raw[4..len].to_vec();
    if sw == 0 {
        Report::Event { device, index, function, data }
    } else {
        Report::Answer { device, index, function, sw, data }
    }
}

/// Words for an error code (the log's).
pub(crate) fn error_words(code: u8) -> &'static str {
    match code {
        0x01 => "unknown",
        0x02 => "invalid argument",
        0x03 => "out of range",
        0x04 => "hardware error",
        0x05 => "not allowed",
        0x06 => "invalid feature index",
        0x07 => "invalid function",
        0x08 => "busy",
        0x09 => "unsupported",
        _ => "error",
    }
}

fn be16(hi: u8, lo: u8) -> u16 {
    u16::from_be_bytes([hi, lo])
}

fn sbe16(hi: u8, lo: u8) -> i16 {
    i16::from_be_bytes([hi, lo])
}

// ------------------------------------------------------------ the root

/// IRoot.getFeature(id): the feature's index (0 = the device has none).
pub(crate) fn get_feature_params(id: u16) -> [u8; 2] {
    id.to_be_bytes()
}

pub(crate) fn feature_index(data: &[u8]) -> Option<u8> {
    data.first().copied().filter(|i| *i != 0)
}

/// IRoot.getProtocolVersion: (major, minor). Function 1, a ping byte.
pub(crate) fn protocol_version(data: &[u8]) -> Option<(u8, u8)> {
    Some((*data.first()?, *data.get(1)?))
}

// ------------------------------------------------------------ the name

/// The device's name, its pieces joined (each answer is up to 16 letters).
pub(crate) fn name_piece(data: &[u8], wanted: usize) -> String {
    let take = wanted.min(data.len());
    String::from_utf8_lossy(&data[..take]).trim_end_matches('\0').to_owned()
}

// ------------------------------------------------------------ the buttons

/// One control of REPROG_CONTROLS_V4 (`getCidInfo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Control {
    /// The control's id (the button's identity everywhere).
    pub cid: u16,
    /// The task it does as made.
    pub task: u16,
    pub flags: u8,
    /// Its place on the mouse (0 = none told).
    pub pos: u8,
    /// Its group, and the groups whose controls it may be remapped to.
    pub group: u8,
    pub gmask: u8,
    pub more: u8,
}

pub(crate) mod cflags {
    pub(crate) const REPROGRAMMABLE: u8 = 0x10;
    pub(crate) const DIVERTABLE: u8 = 0x20;
    pub(crate) const VIRTUAL: u8 = 0x80;
    /// In `more`: it can send its own movement while held (gestures).
    pub(crate) const RAW_XY: u8 = 0x01;
}

pub(crate) fn control(data: &[u8]) -> Option<Control> {
    if data.len() < 9 {
        return None;
    }
    Some(Control {
        cid: be16(data[0], data[1]),
        task: be16(data[2], data[3]),
        flags: data[4],
        pos: data[5],
        group: data[6],
        gmask: data[7],
        more: data[8],
    })
}

impl Control {
    pub(crate) fn divertable(&self) -> bool {
        self.flags & cflags::DIVERTABLE != 0
    }
    pub(crate) fn virtual_(&self) -> bool {
        self.flags & cflags::VIRTUAL != 0
    }
    pub(crate) fn raw_xy(&self) -> bool {
        self.more & cflags::RAW_XY != 0
    }
    /// Whether it may be given `other`'s job (its group in this one's mask).
    pub(crate) fn may_become(&self, other: &Control) -> bool {
        other.group != 0 && self.gmask & (1 << (other.group - 1)) != 0
    }
}

/// `setCidReporting(cid, …)`: divert it (or give it back), with its
/// movement while held or without, and remapped to `remap` (0 = its own:
/// sent as the control itself — a 0 there means "leave the remap as is").
pub(crate) fn set_reporting_params(cid: u16, divert: bool, raw_xy: bool, remap: u16) -> [u8; 5] {
    let remap = if remap == 0 { cid } else { remap };
    // bit 0 divert, 1 divert valid, 4 raw XY, 5 raw XY valid.
    let mut f = 0x02 | 0x20;
    if divert {
        f |= 0x01;
    }
    if raw_xy && divert {
        f |= 0x10;
    }
    let [c0, c1] = cid.to_be_bytes();
    let [r0, r1] = remap.to_be_bytes();
    [c0, c1, f, r0, r1]
}

/// `getCidReporting(cid)` → (diverted, raw XY, remapped to — 0 = itself).
pub(crate) fn reporting(data: &[u8]) -> Option<(bool, bool, u16)> {
    if data.len() < 5 {
        return None;
    }
    let (cid, remap) = (be16(data[0], data[1]), be16(data[3], data[4]));
    Some((data[2] & 0x01 != 0, data[2] & 0x10 != 0, if remap == cid { 0 } else { remap }))
}

/// The diverted buttons' event (function 0): the controls held NOW (up to
/// four; none = all let go).
pub(crate) fn held_controls(data: &[u8]) -> Vec<u16> {
    data.chunks(2).take(4).filter(|c| c.len() == 2).map(|c| be16(c[0], c[1])).filter(|c| *c != 0).collect()
}

/// The diverted movement event (function 1): (dx, dy).
pub(crate) fn raw_xy(data: &[u8]) -> Option<(i16, i16)> {
    if data.len() < 4 {
        return None;
    }
    Some((sbe16(data[0], data[1]), sbe16(data[2], data[3])))
}

// ------------------------------------------------------------ the wheel

/// The wheel's way of turning (SmartShift): it clicks, it spins free, or
/// it changes by itself with how fast it is turned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wheel {
    Ratchet,
    Free,
    /// Click by click, free past this speed (1..=254; 255 = never).
    Smart(u8),
}

/// SMART_SHIFT(_ENHANCED) `getRatchetControlMode` → (wheel, torque).
/// The mode byte: 1 free, 2 ratchet; the second, the speed SmartShift
/// frees it at (0 or 255: SmartShift off).
pub(crate) fn wheel_mode(data: &[u8]) -> Option<(Wheel, Option<u8>)> {
    let (mode, at) = (*data.first()?, *data.get(1)?);
    let wheel = match mode {
        1 => Wheel::Free,
        _ if at != 0 && at != 0xFF => Wheel::Smart(at),
        _ => Wheel::Ratchet,
    };
    Some((wheel, data.get(2).copied().filter(|t| *t != 0)))
}

/// `setRatchetControlMode`: (mode, auto-disengage, torque — 0 = unchanged;
/// the enhanced feature only).
pub(crate) fn set_wheel_params(wheel: Wheel, torque: Option<u8>) -> [u8; 3] {
    let (mode, at) = match wheel {
        Wheel::Free => (1, 0),
        Wheel::Ratchet => (2, 0xFF),
        Wheel::Smart(at) => (2, at.clamp(1, 0xFE)),
    };
    [mode, at, torque.unwrap_or(0)]
}

/// SMART_SHIFT_ENHANCED `getCapabilities`: whether the clicks' force can
/// be set.
pub(crate) fn wheel_has_torque(data: &[u8]) -> bool {
    data.first().is_some_and(|b| b & 0x01 != 0)
}

// ------------------------------------------------------------ the thumb wheel

/// `setThumbwheelReporting(divert, invert)`.
pub(crate) fn set_thumb_params(divert: bool, invert: bool) -> [u8; 2] {
    [u8::from(divert), u8::from(invert)]
}

/// The thumb wheel's event: how far it turned (signed), and whether this
/// is a touch only (no turn).
pub(crate) fn thumb_turn(data: &[u8]) -> Option<i16> {
    if data.len() < 2 {
        return None;
    }
    Some(sbe16(data[0], data[1]))
}

// ------------------------------------------------------------ the sensor

/// ADJUSTABLE_DPI `getSensorDpiList`: after the sensor byte, 16-bit words;
/// a word 0xE0nn means "every nn from the last one up to the next".
pub(crate) fn dpi_list(data: &[u8]) -> Vec<u16> {
    let words: Vec<u16> = data.get(1..).unwrap_or(&[]).chunks(2).filter(|c| c.len() == 2).map(|c| be16(c[0], c[1])).collect();
    let mut out: Vec<u16> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        if w == 0 {
            break;
        }
        if w >> 13 == 0b111 {
            let step = w & 0x1FFF;
            let (Some(&from), Some(&to)) = (out.last(), words.get(i + 1)) else { break };
            if step == 0 || to <= from {
                break;
            }
            let mut d = from + step;
            while d <= to {
                out.push(d);
                d += step;
            }
            i += 2;
            continue;
        }
        out.push(w);
        i += 1;
    }
    out
}

/// `getSensorDpi(sensor)` → (now, default).
pub(crate) fn dpi_now(data: &[u8]) -> Option<(u16, u16)> {
    if data.len() < 5 {
        return None;
    }
    let now = be16(data[1], data[2]);
    let default = be16(data[3], data[4]);
    Some((now, if default == 0 { now } else { default }))
}

pub(crate) fn set_dpi_params(dpi: u16) -> [u8; 3] {
    let [a, b] = dpi.to_be_bytes();
    [0, a, b]
}

// ------------------------------------------------------------ the battery

// ------------------------------------------------------------ the haptics

/// HAPTIC (the MX Master 4): function 1 reads (on, strength 0..=100),
/// function 2 sets them, function 4 plays a waveform (no answer promised).
pub(crate) const HAPTIC_GET: u8 = 1;
pub(crate) const HAPTIC_SET: u8 = 2;
pub(crate) const HAPTIC_PLAY: u8 = 4;

/// The waveforms Golem plays (Solaar's `HapticWaveForms`).
pub(crate) const WAVE_SHARP: u8 = 0x00;
pub(crate) const WAVE_COMPLETED: u8 = 0x07;

/// `get config` → the strength felt (0 = off).
pub(crate) fn haptic_level(data: &[u8]) -> Option<u8> {
    let on = data.first()? & 0x01 != 0;
    Some(if on { (*data.get(1)?).min(100) } else { 0 })
}

/// `set config`: off is sent as off with the middle strength (Solaar's).
pub(crate) fn set_haptic_params(level: u8) -> [u8; 2] {
    if level == 0 { [0, 0x32] } else { [1, level.min(100)] }
}

/// `capabilities` → whether waveform `wave` is one this mouse plays.
pub(crate) fn plays(caps: &[u8], wave: u8) -> bool {
    let Some(b) = caps.get(4..8) else { return false };
    let mask = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    wave < 32 && mask & (1 << wave) != 0
}

// ------------------------------------------------------------ the pressed panel

/// FORCE_SENSING_BUTTON `getInfo(n)` → (changeable, default, max, min).
pub(crate) fn force_info(data: &[u8]) -> Option<(bool, u16, u16, u16)> {
    if data.len() < 8 {
        return None;
    }
    Some((be16(data[0], data[1]) & 1 != 0, be16(data[2], data[3]), be16(data[4], data[5]), be16(data[6], data[7])))
}

pub(crate) fn force_now(data: &[u8]) -> Option<u16> {
    Some(be16(*data.first()?, *data.get(1)?))
}

pub(crate) fn set_force_params(n: u8, value: u16) -> [u8; 3] {
    let [a, b] = value.to_be_bytes();
    [n, a, b]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_long_and_ours() {
        let r = request(DIRECT, 0x0A, 3, &[0x00, 0xC3, 0x03]);
        assert_eq!(&r[..7], &[0x11, 0xFF, 0x0A, 0x3C, 0x00, 0xC3, 0x03]);
        assert_eq!(r.len(), 20);
        assert!(r[7..].iter().all(|b| *b == 0));
    }

    #[test]
    fn answers_events_and_errors_are_told_apart() {
        let mut a = [0u8; 20];
        a[..7].copy_from_slice(&[0x11, 0xFF, 0x00, 0x0C, 0x05, 0x00, 0x01]);
        assert_eq!(parse(&a), Report::Answer { device: 0xFF, index: 0, function: 0, sw: 0x0C, data: a[4..].to_vec() });
        let mut e = [0u8; 20];
        e[..8].copy_from_slice(&[0x11, 0xFF, 0x0A, 0x00, 0x00, 0xC3, 0x00, 0x00]);
        assert!(matches!(parse(&e), Report::Event { index: 0x0A, function: 0, .. }));
        let mut x = [0u8; 20];
        x[..6].copy_from_slice(&[0x11, 0xFF, 0xFF, 0x0A, 0x3C, 0x02]);
        assert_eq!(parse(&x), Report::Error { device: 0xFF, index: 0x0A, function: 3, sw: 0x0C, code: 2 });
        assert_eq!(parse(&[0x02, 0x00, 0x01]), Report::Other);
        assert_eq!(parse(&[0x11, 0xFF]), Report::Other);
    }

    #[test]
    fn a_control_is_read_whole() {
        // The MX Master 3's gesture button: CID C3, task 9D, divertable +
        // persistently divertable + reprogrammable, raw XY.
        let c = control(&[0x00, 0xC3, 0x00, 0x9D, 0x70, 0x00, 0x03, 0x1F, 0x03]).unwrap();
        assert_eq!(c.cid, 0xC3);
        assert!(c.divertable() && c.raw_xy() && !c.virtual_());
        let back = control(&[0x00, 0x53, 0x00, 0x56, 0x30, 0x00, 0x02, 0x1F, 0x00]).unwrap();
        assert!(c.may_become(&back));
    }

    #[test]
    fn a_divert_sets_its_valid_bits() {
        assert_eq!(set_reporting_params(0xC3, true, true, 0), [0x00, 0xC3, 0x33, 0x00, 0xC3]);
        assert_eq!(reporting(&[0x00, 0xC3, 0x01, 0x00, 0xC3]), Some((true, false, 0)));
        assert_eq!(reporting(&[0x00, 0x53, 0x00, 0x00, 0x52]), Some((false, false, 0x52)));
        assert_eq!(reporting(&[0x00, 0x53, 0x00, 0x00, 0x00]), Some((false, false, 0)));
        assert_eq!(set_reporting_params(0xC3, false, true, 0), [0x00, 0xC3, 0x22, 0x00, 0xC3]);
        assert_eq!(set_reporting_params(0x53, false, false, 0x52), [0x00, 0x53, 0x22, 0x00, 0x52]);
    }

    #[test]
    fn the_held_buttons_and_the_movement_read() {
        assert_eq!(held_controls(&[0x00, 0xC3, 0x00, 0x53, 0, 0, 0, 0]), vec![0xC3, 0x53]);
        assert!(held_controls(&[0; 8]).is_empty());
        assert_eq!(raw_xy(&[0xFF, 0xF6, 0x00, 0x05]), Some((-10, 5)));
    }

    #[test]
    fn the_wheels_modes_read_and_are_written() {
        assert_eq!(wheel_mode(&[2, 0x0A, 0x32]), Some((Wheel::Smart(10), Some(50))));
        assert_eq!(wheel_mode(&[2, 0xFF, 0]), Some((Wheel::Ratchet, None)));
        assert_eq!(wheel_mode(&[1, 0x0A]), Some((Wheel::Free, None)));
        assert_eq!(set_wheel_params(Wheel::Smart(12), Some(40)), [2, 12, 40]);
        assert_eq!(set_wheel_params(Wheel::Ratchet, None), [2, 0xFF, 0]);
        assert_eq!(set_wheel_params(Wheel::Free, None), [1, 0, 0]);
    }

    #[test]
    fn a_dpi_list_with_a_range_unrolls() {
        // 200, then every 50 up to 400, then 1000.
        let data = [0x00, 0x00, 0xC8, 0xE0, 0x32, 0x01, 0x90, 0x03, 0xE8, 0x00, 0x00];
        assert_eq!(dpi_list(&data), vec![200, 250, 300, 350, 400, 1000]);
        assert_eq!(dpi_list(&[0x00, 0x03, 0x20, 0x06, 0x40, 0, 0]), vec![800, 1600]);
        assert_eq!(dpi_now(&[0, 0x03, 0xE8, 0x03, 0xE8]), Some((1000, 1000)));
        assert_eq!(set_dpi_params(1600), [0, 0x06, 0x40]);
    }

    #[test]
    fn the_thumb_wheel_reads() {
        assert_eq!(set_thumb_params(true, false), [1, 0]);
        assert_eq!(thumb_turn(&[0xFF, 0xFE, 0, 0, 2]), Some(-2));
    }

    #[test]
    fn the_haptics_read_and_are_written() {
        assert_eq!(haptic_level(&[1, 60, 1]), Some(60));
        assert_eq!(haptic_level(&[0, 60, 1]), Some(0));
        assert_eq!(set_haptic_params(0), [0, 0x32]);
        assert_eq!(set_haptic_params(45), [1, 45]);
        let caps = [0, 0, 0, 0, 0x08, 0x00, 0x7F, 0xFF];
        assert!(plays(&caps, WAVE_SHARP) && plays(&caps, WAVE_COMPLETED) && plays(&caps, 0x1B));
        assert!(!plays(&caps, 0x10) && !plays(&[0; 4], 0));
    }

    #[test]
    fn the_panels_force_reads() {
        assert_eq!(force_info(&[0, 1, 0, 0x64, 0, 0xC8, 0, 0x32]), Some((true, 100, 200, 50)));
        assert_eq!(set_force_params(0, 150), [0, 0, 150]);
        assert!(same_device(DIRECT, 0) && same_device(DIRECT, DIRECT) && !same_device(1, 0));
    }
}

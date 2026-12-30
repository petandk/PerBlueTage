//! Logitech Lightspeed receivers, over HID++ 2.0. Uses only read requests:
//! IRoot GetFeature, the battery status, and once per run the device name and type.

use crate::battery::{Charge, Kind, Level, Reading};
use crate::dongles::{self, Dongle};
use crate::hid::{self, Access, Description, Handle, Io, transfer};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const RECEIVER: (u16, u16) = (0x046d, 0xc547);
/// First paired device.
const DEVICE: u8 = 1;
/// Marks our requests, so replies meant for G HUB (0x0D) are ignored.
const SOFTWARE_ID: u8 = 0x0c;
const SHORT: u8 = 0x10;
const LONG: u8 = 0x11;
const UNIFIED_BATTERY: u16 = 0x1004;
const BATTERY_STATUS: u16 = 0x1000;
const NAME_AND_TYPE: u16 = 0x0005;
const TIMEOUT: Duration = Duration::from_millis(1500);

/// Name and kind, read once.
static IDENTITY: Mutex<Option<(String, Kind)>> = Mutex::new(None);

/// Last level read. The receiver answers the same for a sleeping and a switched-off
/// device, so this is shown, marked as last known, until the device answers again.
static LAST: Mutex<Option<Reading>> = Mutex::new(None);

type Decode = fn(&[u8]) -> Result<Reading, String>;

#[derive(Debug, PartialEq)]
enum Fail {
    Off,
    Other(String),
}

pub fn read(paths: &[String]) -> Option<Dongle> {
    let (mut short, mut long) = (None, None);
    for path in paths.iter().filter(|p| hid::usb_ids(p) == Some(RECEIVER)) {
        let Some(d) = hid::open(path, Access::Describe).ok().and_then(|h| Description::of(&h)) else { continue };
        match (d.caps.UsagePage, d.caps.Usage) {
            (0xff00, 1) => short = Some(path),
            (0xff00, 2) => long = Some(path),
            _ => {}
        }
    }
    let result = match (short, long) {
        (Some(s), Some(l)) => query(s, l),
        (None, None) => return None,
        _ => Err(Fail::Other("one of its HID++ interfaces is missing".into())),
    };
    let result = remember(result, &mut LAST.lock().unwrap());
    let (name, kind) =
        IDENTITY.lock().unwrap().clone().unwrap_or_else(|| ("Logitech device".into(), Kind::Other));
    Some(Dongle {
        id: dongles::id(RECEIVER),
        kind,
        name,
        method: "Logitech HID++",
        off: result == Err(Fail::Off),
        outcome: result.map(|r| vec![r]).map_err(|e| match e {
            Fail::Off => "off, asleep or out of range".into(),
            Fail::Other(e) => e,
        }),
    })
}

fn remember(result: Result<Reading, Fail>, last: &mut Option<Reading>) -> Result<Reading, Fail> {
    match (&result, *last) {
        (Ok(r), _) => *last = Some(*r),
        // It may have been unplugged from its charger since, so do not claim it is charging.
        (Err(Fail::Off), Some(r)) => return Ok(Reading { charging: None, last_known: true, ..r }),
        _ => {}
    }
    result
}

fn query(short: &str, long: &str) -> Result<Reading, Fail> {
    let open = |p| {
        hid::open(p, Access::ReadWrite).map_err(|e| Fail::Other(format!("could not open it: {}", e.message())))
    };
    let link = Link { short: open(short)?, long: open(long)? };
    for (feature, function, decode) in
        [(UNIFIED_BATTERY, 1, unified as Decode), (BATTERY_STATUS, 0, status as Decode)]
    {
        let [hi, lo] = feature.to_be_bytes();
        let index = link.request(0, 0, [hi, lo, 0])?[0];
        if index != 0 {
            let reading = decode(&link.request(index, function, [0; 3])?).map_err(Fail::Other)?;
            let mut known = IDENTITY.lock().unwrap();
            if known.is_none() {
                // The battery matters more than the name, so a failure here is ignored.
                *known = link.identity().ok().flatten();
            }
            return Ok(reading);
        }
    }
    Err(Fail::Other("it has no supported battery feature".into()))
}

struct Link {
    short: Handle,
    long: Handle,
}

impl Link {
    /// Feature 0x0005: name length, name in pieces, and device type.
    fn identity(&self) -> Result<Option<(String, Kind)>, Fail> {
        let [hi, lo] = NAME_AND_TYPE.to_be_bytes();
        let index = self.request(0, 0, [hi, lo, 0])?[0];
        if index == 0 {
            return Ok(None);
        }
        let length = self.request(index, 0, [0; 3])?[0].min(64) as usize;
        let mut name = Vec::new();
        while name.len() < length {
            let piece = self.request(index, 1, [name.len() as u8, 0, 0])?;
            name.extend_from_slice(&piece[..piece.len().min(length - name.len())]);
        }
        let kind = match self.request(index, 2, [0; 3])?[0] {
            0 | 2 => Kind::Keyboard,
            3..=5 => Kind::Mouse,
            _ => Kind::Other,
        };
        let name = String::from_utf8_lossy(&name).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
        Ok((!name.is_empty()).then_some((name, kind)))
    }

    fn request(&self, feature: u8, function: u8, params: [u8; 3]) -> Result<Vec<u8>, Fail> {
        let call = function << 4 | SOFTWARE_ID;
        let request = [SHORT, DEVICE, feature, call, params[0], params[1], params[2]];
        transfer(&self.short, Io::Write(&request), 500)
            .map_err(|e| Fail::Other(format!("write failed: {}", e.message())))?;
        // Windows queues reports for each open handle, so taking turns loses nothing.
        let deadline = Instant::now() + TIMEOUT;
        while Instant::now() < deadline {
            for (handle, size) in [(&self.long, 20), (&self.short, 7)] {
                let mut report = vec![0u8; size];
                if let Ok(n) = transfer(handle, Io::Read(&mut report), 30)
                    && let Some(reply) = parse(&report[..n], feature, call)
                {
                    return reply;
                }
            }
        }
        Err(Fail::Other("no reply from the receiver".into()))
    }
}

/// `None` if the report is not the answer to this request.
fn parse(r: &[u8], feature: u8, call: u8) -> Option<Result<Vec<u8>, Fail>> {
    if r.len() < 7 || !matches!(r[0], SHORT | LONG) || r[1] != DEVICE {
        return None;
    }
    if r[2] == feature && r[3] == call {
        return Some(Ok(r[4..].to_vec()));
    }
    if r[3] != feature || r[4] != call {
        return None;
    }
    match (r[2], r[5]) {
        // HID++ 1.0 errors come from the receiver: connection failed, unknown device, resource error.
        (0x8f, 0x04 | 0x08 | 0x09) => Some(Err(Fail::Off)),
        (0x8f, e) => Some(Err(Fail::Other(format!("receiver error {e:#04x}")))),
        (0xff, e) => Some(Err(Fail::Other(format!("HID++ error {e:#04x}")))),
        _ => None,
    }
}

/// Feature 0x1004: percentage (0 if unsupported), level bits, charging state.
fn unified(p: &[u8]) -> Result<Reading, String> {
    let charge = match (p[0], p[1]) {
        (1..=100, _) => Charge::Percent(p[0]),
        (0, bits) if bits & 8 != 0 => Charge::Level(Level::Full),
        (0, bits) if bits & 4 != 0 => Charge::Level(Level::Medium),
        (0, bits) if bits & 2 != 0 => Charge::Level(Level::Low),
        (0, bits) if bits & 1 != 0 => Charge::Level(Level::Critical),
        _ => return Err(format!("unexpected battery reply {:02x?}", &p[..3])),
    };
    Ok(Reading { charge, charging: Some(matches!(p[2], 1 | 2)), last_known: false })
}

/// Feature 0x1000. Devices may only report a few fixed steps here, so this shows
/// a level, with the same limits as the Linux driver.
fn status(p: &[u8]) -> Result<Reading, String> {
    let level = match (p[2], p[0]) {
        (3, _) => Level::Full,
        (_, 1..=10) => Level::Critical,
        (_, 11..=29) => Level::Low,
        (_, 30..=80) => Level::Medium,
        (_, 81..=100) => Level::Full,
        (1 | 2 | 4, 0) => return Err("charging, level not reported".into()),
        _ => return Err(format!("unexpected battery reply {:02x?}", &p[..3])),
    };
    Ok(Reading { charge: Charge::Level(level), charging: Some(matches!(p[2], 1 | 2 | 4)), last_known: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_only_our_replies() {
        let ok = [LONG, 1, 6, 0x1c, 77, 4, 0, 0];
        assert_eq!(parse(&ok, 6, 0x1c), Some(Ok(vec![77, 4, 0, 0])));
        assert_eq!(parse(&[LONG, 1, 6, 0x1d, 77, 4, 0, 0], 6, 0x1c), None);
        assert_eq!(parse(&[SHORT, 1, 0x8f, 0, 0x0c, 0x08, 0], 0, 0x0c), Some(Err(Fail::Off)));
        assert!(matches!(parse(&[LONG, 1, 0xff, 6, 0x1c, 5, 0], 6, 0x1c), Some(Err(Fail::Other(_)))));
    }

    #[test]
    fn sleeping_device_keeps_last_level() {
        let awake = unified(&[73, 4, 1]).unwrap();
        let mut last = None;
        assert_eq!(remember(Err(Fail::Off), &mut last), Err(Fail::Off));
        assert_eq!(remember(Ok(awake), &mut last), Ok(awake));
        let asleep = remember(Err(Fail::Off), &mut last).unwrap();
        assert_eq!((asleep.charge, asleep.charging, asleep.last_known), (Charge::Percent(73), None, true));
        assert_eq!(remember(Ok(awake), &mut last), Ok(awake));
    }

    #[test]
    fn decodes_batteries() {
        assert_eq!(unified(&[77, 4, 0]).unwrap().charge, Charge::Percent(77));
        assert_eq!(unified(&[0, 2, 1]).unwrap(), Reading { charge: Charge::Level(Level::Low), charging: Some(true), last_known: false });
        assert!(unified(&[0, 0, 0]).is_err());
        assert_eq!(status(&[50, 20, 0]).unwrap().charge, Charge::Level(Level::Medium));
        assert!(status(&[0, 0, 1]).is_err());
    }
}

//! SteelSeries Arctis 7 (2019). Reverse-engineered protocol: sends only the
//! battery request `06 18`, as documented by HeadsetControl and a Linux kernel patch.

use crate::battery::{Charge, Kind, Outcome, Reading};
use crate::dongles::{self, Dongle};
use crate::hid::{self, Access, Description, Io, transfer};
use std::time::{Duration, Instant};

const HEADSET: (u16, u16) = (0x1038, 0x12ad);
const REQUEST: [u8; 2] = [0x06, 0x18];
const OFF: &str = "off or out of range";
const TIMEOUT: Duration = Duration::from_millis(1000);

pub fn read(paths: &[String]) -> Option<Dongle> {
    let (path, d) = paths.iter().filter(|p| hid::usb_ids(p) == Some(HEADSET)).find_map(|path| {
        let d = Description::of(&hid::open(path, Access::Describe).ok()?)?;
        ((d.caps.UsagePage, d.caps.Usage) == (0xff43, 0x0202)).then_some((path, d))
    })?;
    let outcome = query(path, d.caps.InputReportByteLength as usize, d.caps.OutputReportByteLength as usize);
    Some(Dongle {
        id: dongles::id(HEADSET),
        kind: Kind::Headphones,
        name: "SteelSeries Arctis 7".into(),
        method: "SteelSeries HID",
        off: outcome.as_ref().is_err_and(|e| e == OFF),
        outcome,
    })
}

fn query(path: &str, input: usize, output: usize) -> Outcome {
    if output < REQUEST.len() || input < 3 {
        return Err(format!("unexpected report sizes ({input} in, {output} out)"));
    }
    let file = hid::open(path, Access::ReadWrite).map_err(|e| format!("could not open it: {}", e.message()))?;
    let mut request = vec![0u8; output];
    request[..2].copy_from_slice(&REQUEST);
    transfer(&file, Io::Write(&request), 500).map_err(|e| format!("write failed: {}", e.message()))?;
    let mut other = None;
    let deadline = Instant::now() + TIMEOUT;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let mut report = vec![0u8; input];
        let Ok(n) = transfer(&file, Io::Read(&mut report), left.as_millis() as u32 + 1) else { break };
        if report[..n].starts_with(&REQUEST) && n > 2 {
            return parse(report[2]);
        }
        other = Some(format!("{:02x?}", &report[..n.min(8)]));
    }
    Err(other.map_or("no reply from the headset".into(), |o| format!("unexpected reply {o}")))
}

/// Per the kernel patch, a disconnected headset wrongly reports 0, and a full one
/// can report more than 100.
fn parse(value: u8) -> Outcome {
    if value == 0 {
        return Err(OFF.into());
    }
    Ok(vec![Reading { charge: Charge::Percent(value.min(100)), charging: None, last_known: false }])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_is_off_and_full_is_capped() {
        assert_eq!(parse(0), Err(OFF.into()));
        assert_eq!(parse(78).unwrap()[0].charge, Charge::Percent(78));
        assert_eq!(parse(104).unwrap()[0].charge, Charge::Percent(100));
    }
}

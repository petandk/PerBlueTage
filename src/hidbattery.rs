//! Battery fields from the USB HID standard, for any device that declares them.
//! Only reads the description Windows holds and listens. Sends nothing.

use crate::battery::{Charge, Kind, Outcome, Reading};
use crate::dongles::{self, Dongle};
use crate::hid::{self, Access, Description, Io, transfer};
use std::time::{Duration, Instant};
use windows::Win32::Devices::HumanInterfaceDevice::*;

/// (usage page, usage): Battery Strength, and Absolute State Of Charge.
const FIELDS: [(u16, u16); 2] = [(0x06, 0x20), (0x85, 0x65)];
const LISTEN: Duration = Duration::from_millis(1000);

pub fn read(paths: &[String]) -> Vec<Dongle> {
    paths
        .iter()
        .filter_map(|path| {
            let (vid, pid) = hid::usb_ids(path)?;
            let description = Description::of(&hid::open(path, Access::Describe).ok()?)?;
            let outcome = if let Some(field) = find(&description, HidP_Input) {
                listen(path, &description, &field)
            } else if find(&description, HidP_Feature).is_some() {
                Err("declares a battery field that must be requested, which is not supported yet".into())
            } else {
                return None;
            };
            Some(Dongle {
                id: dongles::id((vid, pid)),
                kind: Kind::Other,
                name: format!("USB device {vid:04X}:{pid:04X}"),
                method: "Standard HID battery",
                off: false,
                outcome,
            })
        })
        .collect()
}

fn find(d: &Description, kind: HIDP_REPORT_TYPE) -> Option<HIDP_VALUE_CAPS> {
    let mut count = if kind == HidP_Input { d.caps.NumberInputValueCaps } else { d.caps.NumberFeatureValueCaps };
    if count == 0 {
        return None;
    }
    let mut values = vec![HIDP_VALUE_CAPS::default(); count as usize];
    if unsafe { HidP_GetValueCaps(kind, values.as_mut_ptr(), &mut count, d.data) } != HIDP_STATUS_SUCCESS {
        return None;
    }
    values.truncate(count as usize);
    values.into_iter().find(|v| FIELDS.iter().any(|&(page, usage)| {
        // For a single usage, UsageMin overlaps Usage.
        let (min, max) = unsafe { (v.Anonymous.Range.UsageMin, v.Anonymous.Range.UsageMax) };
        v.UsagePage == page && if v.IsRange != 0 { (min..=max).contains(&usage) } else { min == usage }
    }))
}

fn listen(path: &str, d: &Description, field: &HIDP_VALUE_CAPS) -> Outcome {
    let file = hid::open(path, Access::Listen).map_err(|e| format!("could not open it: {}", e.message()))?;
    let deadline = Instant::now() + LISTEN;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let mut report = vec![0u8; d.caps.InputReportByteLength as usize];
        let Ok(n) = transfer(&file, Io::Read(&mut report), left.as_millis() as u32 + 1) else { break };
        for (page, usage) in FIELDS {
            let mut value = 0;
            let status = unsafe {
                HidP_GetUsageValue(HidP_Input, page, None, usage, &mut value, d.data, &report[..n])
            };
            if status == HIDP_STATUS_SUCCESS {
                return percent(value, field.LogicalMin, field.LogicalMax);
            }
        }
    }
    Err("declares a battery field but sent no value".into())
}

/// Only a 0-100 scale is a real percentage. Other scales are not converted.
fn percent(value: u32, min: i32, max: i32) -> Outcome {
    if (min, max) != (0, 100) || value > 100 {
        return Err(format!("reports {value} on a {min} to {max} scale, not a percentage"));
    }
    Ok(vec![Reading { charge: Charge::Percent(value as u8), charging: None, last_known: false }])
}

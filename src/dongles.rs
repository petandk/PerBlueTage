//! Wireless devices behind USB dongles, which Windows does not list as Bluetooth.

use crate::battery::{Kind, Outcome};
use crate::{arctis, hid, hidbattery, logitech};

pub struct Dongle {
    /// Stable ID, e.g. "usb:046d:c547".
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub method: &'static str,
    /// The dongle answered that its device is off or out of range.
    pub off: bool,
    pub outcome: Outcome,
}

/// Checks every USB HID device for standard battery fields, and queries only
/// the dongles whose protocol is known. Devices in `skip` are not opened at all.
pub fn list(skip: &[String]) -> Vec<Dongle> {
    let paths: Vec<String> = hid::paths().into_iter().filter(|p| hid::usb_ids(p).is_some_and(|ids| !skip.contains(&id(ids)))).collect();
    let mut out = Vec::new();
    std::thread::scope(|s| {
        let jobs = [
            s.spawn(|| hidbattery::read(&paths)),
            s.spawn(|| logitech::read(&paths).into_iter().collect()),
            s.spawn(|| arctis::read(&paths).into_iter().collect()),
        ];
        for job in jobs {
            out.extend(job.join().unwrap_or_default());
        }
    });
    out
}

pub fn id((vid, pid): (u16, u16)) -> String {
    format!("usb:{vid:04x}:{pid:04x}")
}

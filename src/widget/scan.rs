//! Collects what the widget shows: one tile per battery of each connected device.

pub use perbluetage::battery::Kind;
use perbluetage::battery::{Charge, Outcome, Reading};
use perbluetage::devices::{self, Device};
use perbluetage::{dongles, gatt, nintendo, winprop};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::Win32::Devices::Bluetooth::{BLUETOOTH_DEVICE_INFO, BluetoothGetDeviceInfo};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    /// Stable device ID for the settings file.
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// `None` when no method could read the battery.
    pub reading: Option<Reading>,
}

pub struct Scan {
    pub tiles: Vec<Tile>,
    /// A dongle's device is off or asleep, so it is worth checking again soon.
    pub waiting: bool,
}

impl Tile {
    pub fn last_known(&self) -> bool {
        self.reading.is_some_and(|r| r.last_known)
    }

    pub fn value(&self) -> String {
        match self.reading.map(|r| r.charge) {
            Some(Charge::Percent(p)) => format!("{p}%"),
            Some(Charge::Level(l)) => format!("{l:?}"),
            None => "Can't read".into(),
        }
    }
}

const TIMEOUT: Duration = Duration::from_secs(15);

/// Devices in `skip` are hidden by the user and are not queried.
pub fn connected(skip: &[String]) -> Result<Scan, String> {
    let usb = {
        let skip = skip.to_vec();
        std::thread::spawn(move || dongles::list(&skip))
    };
    let devices: Vec<Device> =
        devices::list()?.into_iter().filter(|d| d.connected() && !skip.contains(&id(d))).collect();
    let mut outcomes: Vec<Option<Outcome>> = vec![None; devices.len()];
    let (tx, rx) = mpsc::channel();
    for (i, device) in devices.iter().enumerate() {
        // The Windows property is a cheap local lookup. Only the other methods can block.
        match winprop::read(device) {
            Ok(r) => outcomes[i] = Some(Ok(r)),
            Err(_) => {
                let (tx, device) = (tx.clone(), device.clone());
                std::thread::spawn(move || {
                    let _ = tx.send((i, nintendo::read(&device).or_else(|_| gatt::read(&device))));
                });
            }
        }
    }
    drop(tx);
    let deadline = Instant::now() + TIMEOUT;
    while let Ok((i, o)) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        outcomes[i] = Some(o);
    }

    let mut tiles = Vec::new();
    for (device, outcome) in devices.iter().zip(outcomes) {
        let tile = |reading| Tile { id: id(device), name: device.name.clone(), kind: kind(device), reading };
        match outcome {
            Some(Ok(readings)) => tiles.extend(readings.into_iter().map(|r| tile(Some(r)))),
            _ => tiles.push(tile(None)),
        }
    }
    // Every dongle query has its own time limit, so this cannot wait forever.
    let usb = usb.join().unwrap_or_default();
    let mut waiting = usb.iter().any(|d| d.off);
    for d in usb.into_iter().filter(|d| !d.off) {
        let tile = |reading| Tile { id: d.id.clone(), name: d.name.clone(), kind: d.kind, reading };
        match d.outcome {
            Ok(readings) => tiles.extend(readings.into_iter().map(|r| tile(Some(r)))),
            Err(_) => tiles.push(tile(None)),
        }
    }
    waiting |= tiles.iter().any(Tile::last_known);
    Ok(Scan { tiles, waiting })
}

fn id(device: &Device) -> String {
    format!("bt:{:012x}", device.address)
}

/// Sample tiles for checking the drawing code.
#[cfg(debug_assertions)]
pub fn demo() -> Scan {
    use perbluetage::battery::{Charge::*, Level};
    let tile = |name: &str, kind, value: Option<(_, _)>| Tile {
        id: format!("demo:{name}"),
        name: name.into(),
        kind,
        reading: value.map(|(charge, charging)| Reading { charge, charging, last_known: false }),
    };
    let mut tiles = vec![
        tile("Headphones", Kind::Headphones, Some((Percent(78), None))),
        tile("Mouse", Kind::Mouse, Some((Percent(45), None))),
        tile("Pro Controller", Kind::Gamepad, Some((Level(Level::Full), None))),
        tile("Joy-Con (L)", Kind::Gamepad, Some((Level(Level::Medium), Some(true)))),
        tile("Keyboard", Kind::Keyboard, Some((Percent(15), None))),
        tile("Joy-Con (R)", Kind::Gamepad, Some((Level(Level::Critical), Some(false)))),
        tile("Sleeping mouse", Kind::Mouse, Some((Percent(60), None))),
        tile("Phone", Kind::Phone, None),
    ];
    tiles[6].reading.as_mut().unwrap().last_known = true;
    Scan { tiles, waiting: false }
}
fn kind(device: &Device) -> Kind {
    let name = device.name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    if device.classic
        && let Some(k) = class_of_device(device.address).and_then(kind_from_class)
    {
        k
    } else if has(&["controller", "gamepad", "joy-con", "stadia"]) {
        Kind::Gamepad
    } else if has(&["headphone", "headset", "earbud", "buds", "airpods"]) {
        Kind::Headphones
    } else if has(&["keyboard"]) {
        Kind::Keyboard
    } else if has(&["mouse"]) {
        Kind::Mouse
    } else {
        Kind::Other
    }
}

/// Windows' stored Class of Device for a classic device. No radio traffic.
fn class_of_device(address: u64) -> Option<u32> {
    let mut info = BLUETOOTH_DEVICE_INFO { dwSize: size_of::<BLUETOOTH_DEVICE_INFO>() as u32, ..Default::default() };
    info.Address.Anonymous.ullLong = address;
    (unsafe { BluetoothGetDeviceInfo(None, &mut info) } == 0).then_some(info.ulClassofDevice)
}

fn kind_from_class(class: u32) -> Option<Kind> {
    match (class >> 8) & 0x1f {
        2 => Some(Kind::Phone),
        4 => Some(Kind::Headphones),
        5 => match ((class >> 6) & 3, (class >> 2) & 0xf) {
            (0, 1 | 2) => Some(Kind::Gamepad),
            (1 | 3, _) => Some(Kind::Keyboard),
            (2, _) => Some(Kind::Mouse),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_class_of_device() {
        assert_eq!(kind_from_class(0x002508), Some(Kind::Gamepad));
        assert_eq!(kind_from_class(0x002540), Some(Kind::Keyboard));
        assert_eq!(kind_from_class(0x002580), Some(Kind::Mouse));
        assert_eq!(kind_from_class(0x240404), Some(Kind::Headphones));
        assert_eq!(kind_from_class(0x5A020C), Some(Kind::Phone));
        assert_eq!(kind_from_class(0), None);
    }
}

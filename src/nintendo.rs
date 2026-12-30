//! Method 3: original Nintendo Switch controllers over Bluetooth HID.
//! Reverse-engineered protocol: the high nibble of byte 2 in standard input
//! reports is the battery, 8 = full down to 0 = empty, lowest bit = charging.

use crate::battery::{Charge, Level, Outcome, Reading};
use crate::devices::{Device, address_in, locate, split_multi_sz, utf16_bytes};
use crate::hid::{self, Access, Description, Io, transfer};
use std::time::{Duration, Instant};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::{DEVPKEY_Device_InstanceId, DEVPROPTYPE};
use windows::core::{HSTRING, PCWSTR};

const VENDOR: u16 = 0x057e;
/// Joy-Con L and R, Pro Controller, SNES, N64 and Mega Drive controllers.
const PRODUCTS: [u16; 6] = [0x2006, 0x2007, 0x2009, 0x2017, 0x2019, 0x201e];
/// Joy-Con 2 R and L, Pro Controller 2, GameCube controller: another protocol.
const SWITCH2: [u16; 4] = [0x2066, 0x2067, 0x2069, 0x2073];

pub fn read(device: &Device) -> Outcome {
    let Some(product) = device.nodes.iter().find_map(|id| nintendo_product(id)) else {
        return Err("not a Nintendo controller".into());
    };
    if SWITCH2.contains(&product) {
        return Err("Switch 2 controllers are not supported yet".into());
    }
    if !PRODUCTS.contains(&product) {
        return Err(format!("unsupported Nintendo product {product:04x}"));
    }
    if !device.classic_connected {
        return Err("not connected".into());
    }
    let path = hid_path(device.address).ok_or("its HID interface was not found")?;
    query(&path)
}

/// Product ID if the instance ID carries Nintendo's vendor ID ("VID&0002057E_PID&2009").
fn nintendo_product(id: &str) -> Option<u16> {
    let id = id.to_ascii_uppercase();
    let (_, rest) = id.split_once("VID&")?;
    let (vid, rest) = rest.split_once("_PID&")?;
    let vid = u16::from_str_radix(vid.get(vid.len().checked_sub(4)?..)?, 16).ok()?;
    if vid != VENDOR {
        return None;
    }
    u16::from_str_radix(rest.get(..4)?, 16).ok()
}

/// The HID interface whose parent node belongs to this Bluetooth address.
fn hid_path(address: u64) -> Option<String> {
    hid::paths().into_iter().find(|path| parent_address(path) == Some(address))
}

fn parent_address(path: &str) -> Option<u64> {
    let path = HSTRING::from(path);
    let mut kind = DEVPROPTYPE::default();
    let mut buf = [0u8; 1024];
    let mut size = buf.len() as u32;
    let r = unsafe {
        CM_Get_Device_Interface_PropertyW(
            PCWSTR(path.as_ptr()), &DEVPKEY_Device_InstanceId, &mut kind, Some(buf.as_mut_ptr()), &mut size, 0,
        )
    };
    if r != CR_SUCCESS {
        return None;
    }
    let node = locate(&utf16_bytes(&buf[..size as usize]))?;
    let mut parent = 0;
    if unsafe { CM_Get_Parent(&mut parent, node, 0) } != CR_SUCCESS {
        return None;
    }
    let mut id = [0u16; 256];
    if unsafe { CM_Get_Device_IDW(parent, &mut id, 0) } != CR_SUCCESS {
        return None;
    }
    address_in(split_multi_sz(&id).first()?)
}

fn query(path: &str) -> Outcome {
    let file = hid::open(path, Access::ReadWrite)
    .map_err(|e| format!("could not open the controller: {}", e.message()))?;
    let caps = Description::of(&file).ok_or("could not read its HID description")?.caps;
    let (input, output) = (caps.InputReportByteLength.max(3) as usize, caps.OutputReportByteLength as usize);

    // Output report 0x01: counter, 8 bytes of neutral rumble, then subcommand 0x00
    // ("get controller state"), which changes nothing on the controller.
    let mut request = vec![0u8; output.max(49)];
    request[0] = 0x01;
    request[2..10].copy_from_slice(&[0x00, 0x01, 0x40, 0x40, 0x00, 0x01, 0x40, 0x40]);

    let mut last_error = String::from("no reply from the controller");
    for attempt in 0..3u8 {
        request[1] = attempt;
        if let Err(e) = transfer(&file, Io::Write(&request), 500) {
            last_error = format!("write failed: {}", e.message());
            continue;
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            let mut report = vec![0u8; input];
            match transfer(&file, Io::Read(&mut report), left.as_millis() as u32 + 1) {
                // Simple 0x3F button reports have no battery data, so keep reading.
                Ok(n) => {
                    if let Some(reading) = parse(&report[..n]) {
                        return reading.map(|r| vec![r]);
                    }
                }
                Err(_) => break,
            }
        }
    }
    Err(last_error)
}

/// `None` if this report type carries no battery data.
fn parse(report: &[u8]) -> Option<Result<Reading, String>> {
    let (&id, &status) = (report.first()?, report.get(2)?);
    if !matches!(id, 0x21 | 0x30 | 0x31) {
        return None;
    }
    let level = match status >> 5 {
        0 => Level::Empty,
        1 => Level::Critical,
        2 => Level::Low,
        3 => Level::Medium,
        4 => Level::Full,
        n => return Some(Err(format!("unknown battery level {n}"))),
    };
    Some(Ok(Reading {
        charge: Charge::Level(level),
        charging: Some(status & 0x10 != 0),
        last_known: false,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_battery_byte() {
        let get = |b| parse(&[0x21, 0, b]).unwrap().map(|r| (r.charge, r.charging));
        assert_eq!(get(0x80), Ok((Charge::Level(Level::Full), Some(false))));
        assert_eq!(get(0x7E), Ok((Charge::Level(Level::Medium), Some(true))));
        assert_eq!(get(0x40), Ok((Charge::Level(Level::Low), Some(false))));
        assert_eq!(get(0x20), Ok((Charge::Level(Level::Critical), Some(false))));
        assert_eq!(get(0x0E), Ok((Charge::Level(Level::Empty), Some(false))));
        assert!(get(0xA0).is_err());
        assert!(parse(&[0x3F, 0, 0x80]).is_none());
        assert!(parse(&[0x21]).is_none());
    }

    #[test]
    fn recognises_nintendo() {
        assert_eq!(nintendo_product(r"BTHENUM\{00001124-0000-1000-8000-00805F9B34FB}_VID&0002057E_PID&2009\B&1"), Some(0x2009));
        assert_eq!(nintendo_product(r"BTHLEDEVICE\{0000180F-0000-1000-8000-00805F9B34FB}_DEV_VID&02045E_PID&0B20_REV&0513_AABBCCDDEEFF\C"), None);
    }
}

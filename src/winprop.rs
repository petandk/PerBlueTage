//! Method 2: the battery value Windows stores for a device, mostly for classic
//! headsets. The key is community-documented; Microsoft publishes no definition.

use crate::battery::{Charge, Outcome, Reading};
use crate::devices::{Device, locate, property};
use windows::Win32::Devices::Properties::DEVPROP_TYPE_BYTE;
use windows::Win32::Foundation::DEVPROPKEY;
use windows::core::GUID;

const BATTERY: DEVPROPKEY =
    DEVPROPKEY { fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5), pid: 2 };

pub fn read(device: &Device) -> Outcome {
    // For classic headsets the value can be on a service node (hands-free), not the device.
    for id in &device.nodes {
        let Some((kind, bytes)) = locate(id).and_then(|n| property(n, &BATTERY)) else { continue };
        match (kind, bytes.as_slice()) {
            (DEVPROP_TYPE_BYTE, &[p]) if p <= 100 => {
                return Ok(vec![Reading {
                    charge: Charge::Percent(p),
                    charging: None,
                    last_known: !device.connected(),
                }]);
            }
            _ => return Err(format!("unexpected value (type {}, bytes {bytes:?})", kind.0)),
        }
    }
    Err("Windows has no battery value for it".into())
}

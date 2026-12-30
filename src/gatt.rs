//! Method 1: the BLE GATT Battery Service (0x180F, characteristic 0x2A19).

use crate::battery::{Charge, Outcome, Reading};
use crate::devices::Device;
use windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus;
use windows::Devices::Bluetooth::{BluetoothCacheMode, BluetoothConnectionStatus, BluetoothLEDevice};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Storage::Streams::DataReader;
use windows::core::{GUID, HSTRING};

const SERVICE: GUID = GUID::from_u128(0x0000180f_0000_1000_8000_00805f9b34fb);
const LEVEL: GUID = GUID::from_u128(0x00002a19_0000_1000_8000_00805f9b34fb);

pub fn read(device: &Device) -> Outcome {
    if !device.le {
        return Err("not a BLE device".into());
    }
    // An uncached read would make Windows connect to the device.
    if !device.le_connected {
        return Err("BLE not connected".into());
    }
    let id = le_id(device.address).map_err(win)?.ok_or("Windows did not list it as a paired BLE device")?;
    let le = BluetoothLEDevice::FromIdAsync(&id).and_then(|op| op.join()).map_err(win)?;
    let result = read_open(&le);
    let _ = le.Close();
    result
}

fn read_open(le: &BluetoothLEDevice) -> Outcome {
    if le.ConnectionStatus().map_err(win)? != BluetoothConnectionStatus::Connected {
        return Err("BLE not connected".into());
    }
    let found = le
        .GetGattServicesForUuidWithCacheModeAsync(SERVICE, BluetoothCacheMode::Cached)
        .and_then(|op| op.join())
        .map_err(win)?;
    check(found.Status().map_err(win)?)?;
    let mut readings = Vec::new();
    let mut error = None;
    for service in found.Services().map_err(win)? {
        let chars = service
            .GetCharacteristicsForUuidWithCacheModeAsync(LEVEL, BluetoothCacheMode::Cached)
            .and_then(|op| op.join())
            .map_err(win)
            .and_then(|r| {
                check(r.Status().map_err(win)?)?;
                r.Characteristics().map_err(win)
            });
        match chars {
            Ok(chars) => {
                for c in chars {
                    let value = c
                        .ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached)
                        .and_then(|op| op.join())
                        .map_err(win)
                        .and_then(|r| {
                            check(r.Status().map_err(win)?)?;
                            let reader = DataReader::FromBuffer(&r.Value().map_err(win)?).map_err(win)?;
                            reader.ReadByte().map_err(win)
                        });
                    match value {
                        Ok(p) if p <= 100 => readings.push(Reading {
                            charge: Charge::Percent(p),
                            charging: None,
                            last_known: false,
                        }),
                        Ok(p) => error = Some(format!("invalid battery value {p}")),
                        Err(e) => error = Some(e),
                    }
                }
            }
            Err(e) => error = Some(e),
        }
        let _ = service.Close();
    }
    if readings.is_empty() {
        return Err(error.unwrap_or_else(|| "no Battery Service".into()));
    }
    Ok(readings)
}

/// The WinRT ID ends with the device address, e.g. "...-aa:bb:cc:dd:ee:ff".
fn le_id(address: u64) -> windows::core::Result<Option<HSTRING>> {
    let b = address.to_be_bytes();
    let suffix = b[2..].iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(":");
    let selector = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)?;
    for info in DeviceInformation::FindAllAsyncAqsFilter(&selector)?.join()? {
        let id = info.Id()?;
        if id.to_string_lossy().to_lowercase().ends_with(&suffix) {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

fn check(status: GattCommunicationStatus) -> Result<(), String> {
    match status {
        GattCommunicationStatus::Success => Ok(()),
        GattCommunicationStatus::Unreachable => Err("device unreachable".into()),
        GattCommunicationStatus::AccessDenied => Err("access denied by Windows".into()),
        GattCommunicationStatus::ProtocolError => Err("GATT protocol error".into()),
        s => Err(format!("GATT status {}", s.0)),
    }
}

fn win(e: windows::core::Error) -> String {
    format!("{} ({:#010x})", e.message(), e.code().0)
}

//! Lists paired Bluetooth devices through the Configuration Manager API.

use std::collections::BTreeMap;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::*;
use windows::Win32::Foundation::DEVPROPKEY;
use windows::core::{HSTRING, PCWSTR};

#[derive(Clone, Debug, Default)]
pub struct Device {
    pub address: u64,
    pub name: String,
    pub classic: bool,
    pub le: bool,
    pub classic_connected: bool,
    pub le_connected: bool,
    /// Device nodes for this address: the device itself first, then its services.
    pub nodes: Vec<String>,
}

impl Device {
    pub fn connected(&self) -> bool {
        self.classic_connected || self.le_connected
    }
}

pub fn list() -> Result<Vec<Device>, String> {
    let mut map: BTreeMap<u64, Device> = BTreeMap::new();
    let mut services = Vec::new();
    for enumerator in ["BTHENUM", "BTHLE", "BTHLEDEVICE"] {
        for id in instance_ids(enumerator)? {
            let Some(address) = address_in(&id) else { continue };
            let upper = id.to_ascii_uppercase();
            let classic = upper.starts_with("BTHENUM\\DEV_");
            if !classic && !upper.starts_with("BTHLE\\DEV_") {
                services.push((address, id));
                continue;
            }
            let Some(node) = locate(&id) else { continue };
            let connected = is_connected(node);
            let d = map.entry(address).or_default();
            d.address = address;
            if d.name.is_empty() {
                d.name = string_property(node, &DEVPKEY_Device_FriendlyName)
                    .or_else(|| string_property(node, &DEVPKEY_NAME))
                    .unwrap_or_default();
            }
            if classic {
                d.classic = true;
                d.classic_connected = connected;
            } else {
                d.le = true;
                d.le_connected = connected;
            }
            d.nodes.push(id);
        }
    }
    for (address, id) in services {
        if let Some(d) = map.get_mut(&address) {
            d.nodes.push(id);
        }
    }
    let mut out: Vec<Device> = map.into_values().collect();
    out.sort_by_key(|d| (!d.connected(), d.name.to_lowercase()));
    Ok(out)
}

fn is_connected(node: u32) -> bool {
    let mut status = CM_DEVNODE_STATUS_FLAGS::default();
    let mut problem = CM_PROB::default();
    let r = unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, node, 0) };
    r == CR_SUCCESS && status.0 & DN_DEVICE_DISCONNECTED.0 == 0
}

fn instance_ids(enumerator: &str) -> Result<Vec<String>, String> {
    let filter = HSTRING::from(enumerator);
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    // The list can grow between the size call and the list call, so retry.
    for _ in 0..4 {
        let mut len = 0;
        let r = unsafe { CM_Get_Device_ID_List_SizeW(&mut len, &filter, flags) };
        if r != CR_SUCCESS {
            // The enumerator does not exist, e.g. no BLE device was ever paired.
            return Ok(Vec::new());
        }
        let mut buf = vec![0u16; len.max(1) as usize];
        match unsafe { CM_Get_Device_ID_ListW(&filter, &mut buf, flags) } {
            CR_SUCCESS => return Ok(split_multi_sz(&buf)),
            CR_BUFFER_SMALL => continue,
            e => return Err(format!("listing {enumerator} devices failed (CONFIGRET {})", e.0)),
        }
    }
    Err(format!("the {enumerator} device list kept changing"))
}

pub fn split_multi_sz(buf: &[u16]) -> Vec<String> {
    buf.split(|&c| c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}

pub fn locate(id: &str) -> Option<u32> {
    let id = HSTRING::from(id);
    let mut node = 0;
    let r = unsafe { CM_Locate_DevNodeW(&mut node, PCWSTR(id.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) };
    (r == CR_SUCCESS).then_some(node)
}

/// Raw property bytes and their type.
pub fn property(node: u32, key: &DEVPROPKEY) -> Option<(DEVPROPTYPE, Vec<u8>)> {
    let mut kind = DEVPROPTYPE::default();
    let mut buf = vec![0u8; 1024];
    let mut size = buf.len() as u32;
    let r = unsafe { CM_Get_DevNode_PropertyW(node, key, &mut kind, Some(buf.as_mut_ptr()), &mut size, 0) };
    if r != CR_SUCCESS {
        return None;
    }
    buf.truncate(size as usize);
    Some((kind, buf))
}

pub fn string_property(node: u32, key: &DEVPROPKEY) -> Option<String> {
    let (kind, bytes) = property(node, key)?;
    (kind == DEVPROP_TYPE_STRING).then(|| utf16_bytes(&bytes)).filter(|s| !s.is_empty())
}

pub fn utf16_bytes(bytes: &[u8]) -> String {
    let w: Vec<u16> = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    String::from_utf16_lossy(&w).trim_end_matches('\0').to_string()
}

/// Finds the remote Bluetooth address in an instance ID. Text in braces is
/// skipped, because the end of a service UUID also looks like an address.
pub fn address_in(id: &str) -> Option<u64> {
    let mut depth = 0;
    let clean: String = id
        .chars()
        .map(|c| match c {
            '{' => { depth += 1; ' ' }
            '}' => { depth -= 1; ' ' }
            c if depth == 0 => c,
            _ => ' ',
        })
        .collect();
    clean
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() == 12)
        .find_map(|t| u64::from_str_radix(t, 16).ok())
        .filter(|&a| a != 0)
}

#[cfg(test)]
mod tests {
    use super::address_in;

    #[test]
    fn finds_addresses() {
        let a = Some(0xAABBCCDDEEFF);
        assert_eq!(address_in(r"BTHENUM\DEV_AABBCCDDEEFF\B&1&0&BLUETOOTHDEVICE_AABBCCDDEEFF"), a);
        assert_eq!(address_in(r"BTHENUM\{0000111E-0000-1000-8000-00805F9B34FB}_VID&0002057E_PID&2009\B&62&0&AABBCCDDEEFF_C00000000"), a);
        assert_eq!(address_in(r"BTHLEDEVICE\{0000180F-0000-1000-8000-00805F9B34FB}_DEV_VID&02045E_PID&0B20_REV&0513_AABBCCDDEEFF\C&D9&0&0012"), a);
        assert_eq!(address_in(r"BTHENUM\{0000111E-0000-1000-8000-00805F9B34FB}_LOCALMFG&0000\B&62&0&000000000000_00000000"), None);
    }
}

//! HID helpers shared by the vendor modules.

use crate::devices::split_multi_sz;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::HumanInterfaceDevice::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::*;
use windows::Win32::System::Threading::CreateEventW;
use windows::core::{HSTRING, PCWSTR};

/// Paths of all HID interfaces present. Does not open them.
pub fn paths() -> Vec<String> {
    let guid = unsafe { HidD_GetHidGuid() };
    let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    let mut len = 0;
    if unsafe { CM_Get_Device_Interface_List_SizeW(&mut len, &guid, PCWSTR::null(), flags) } != CR_SUCCESS {
        return Vec::new();
    }
    let mut buf = vec![0u16; len as usize + 512];
    if unsafe { CM_Get_Device_Interface_ListW(&guid, PCWSTR::null(), &mut buf, flags) } != CR_SUCCESS {
        return Vec::new();
    }
    split_multi_sz(&buf)
}

/// Vendor and product ID of a USB path such as `\\?\hid#vid_046d&pid_c547&mi_02&col01#...`.
/// Bluetooth paths start with a service UUID and give `None`.
pub fn usb_ids(path: &str) -> Option<(u16, u16)> {
    let path = path.to_ascii_lowercase();
    let rest = path.split_once("hid#vid_")?.1;
    let vid = u16::from_str_radix(rest.get(..4)?, 16).ok()?;
    let pid = u16::from_str_radix(rest.get(4..)?.strip_prefix("&pid_")?.get(..4)?, 16).ok()?;
    Some((vid, pid))
}

pub struct Handle(pub HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[derive(Clone, Copy)]
pub enum Access {
    /// Only the description Windows already holds. No reports can be exchanged.
    Describe,
    Listen,
    ReadWrite,
}

pub fn open(path: &str, access: Access) -> windows::core::Result<Handle> {
    let path = HSTRING::from(path);
    let access = match access {
        Access::Describe => 0,
        Access::Listen => GENERIC_READ.0,
        Access::ReadWrite => GENERIC_READ.0 | GENERIC_WRITE.0,
    };
    unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()), access, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED, None,
        )
    }
    .map(Handle)
}

/// The parsed report description that Windows read when the device was plugged in.
pub struct Description {
    pub data: PHIDP_PREPARSED_DATA,
    pub caps: HIDP_CAPS,
}

impl Description {
    pub fn of(handle: &Handle) -> Option<Self> {
        let mut data = PHIDP_PREPARSED_DATA::default();
        if unsafe { HidD_GetPreparsedData(handle.0, &mut data) } == 0 {
            return None;
        }
        let mut d = Self { data, caps: HIDP_CAPS::default() };
        (unsafe { HidP_GetCaps(data, &mut d.caps) } == HIDP_STATUS_SUCCESS).then_some(d)
    }
}

impl Drop for Description {
    fn drop(&mut self) {
        unsafe { HidD_FreePreparsedData(self.data) };
    }
}

pub enum Io<'a> {
    Read(&'a mut [u8]),
    Write(&'a [u8]),
}

/// One read or write with a timeout. On timeout the I/O is cancelled and waited
/// for, so the kernel never touches the buffer after this returns.
pub fn transfer(file: &Handle, io: Io, timeout_ms: u32) -> windows::core::Result<usize> {
    unsafe {
        let event = Handle(CreateEventW(None, true, false, PCWSTR::null())?);
        let mut ov = OVERLAPPED { hEvent: event.0, ..Default::default() };
        let started = match io {
            Io::Read(buf) => ReadFile(file.0, Some(buf), None, Some(&mut ov)),
            Io::Write(buf) => WriteFile(file.0, Some(buf), None, Some(&mut ov)),
        };
        if let Err(e) = started
            && e.code() != ERROR_IO_PENDING.to_hresult()
        {
            return Err(e);
        }
        let mut n = 0;
        let result = GetOverlappedResultEx(file.0, &ov, &mut n, timeout_ms, false);
        if let Err(e) = result {
            let _ = CancelIoEx(file.0, Some(&ov));
            // If it finished just before the cancel, this succeeds and the data is good.
            GetOverlappedResult(file.0, &ov, &mut n, true).map_err(|_| e)?;
        }
        Ok(n as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::usb_ids;

    #[test]
    fn reads_usb_ids() {
        assert_eq!(usb_ids(r"\\?\HID#VID_046D&PID_C547&MI_02&Col01#8&1#{4d1e55b2}"), Some((0x046d, 0xc547)));
        assert_eq!(usb_ids(r"\\?\HID#{00001124-0000-1000-8000-00805f9b34fb}_VID&0002057e_PID&2009#9"), None);
    }
}

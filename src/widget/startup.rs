//! "Start with Windows", through the current user's Run key. No admin rights.

use std::path::Path;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR, w};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
/// Where Task Manager keeps its own switch. Undocumented, so it is only read.
const APPROVED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const NAME: PCWSTR = w!("PerBlueTage");
/// Documented limit for a Run command line.
const MAX_COMMAND: usize = 260;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Off,
    On,
    DisabledInTaskManager,
}

pub fn state(exe: &Path) -> State {
    match read(RUN) {
        Some(cmd) if cmd.eq_ignore_ascii_case(&command(exe)) => {
            if disabled_in_task_manager() { State::DisabledInTaskManager } else { State::On }
        }
        _ => State::Off,
    }
}

pub fn set(exe: &Path, on: bool) -> Result<(), String> {
    if on { write(RUN, &command(exe)) } else { delete(RUN) }
}

fn command(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

fn read(key: PCWSTR) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = size_of_val(&buf) as u32;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key, NAME, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size))
    };
    (r == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buf[..size as usize / 2]).trim_end_matches('\0').into())
}

fn write(key: PCWSTR, command: &str) -> Result<(), String> {
    let text = HSTRING::from(command);
    if text.len() > MAX_COMMAND {
        return Err("The program's path is too long for Windows' startup list.".into());
    }
    let bytes = (text.len() as u32 + 1) * 2;
    check(unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, NAME, REG_SZ.0, Some(text.as_ptr().cast()), bytes) })
}

fn delete(key: PCWSTR) -> Result<(), String> {
    match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key, NAME) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        r => check(r),
    }
}

fn check(r: WIN32_ERROR) -> Result<(), String> {
    if r == ERROR_SUCCESS { Ok(()) } else { Err(r.to_hresult().message()) }
}

/// An odd first byte means disabled.
fn disabled_in_task_manager() -> bool {
    let mut buf = [0u8; 64];
    let mut size = buf.len() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER, APPROVED, NAME, RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr().cast()), Some(&mut size),
        )
    };
    r == ERROR_SUCCESS && size > 0 && buf[0] & 1 == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uses a scratch key, never the real Run key.
    #[test]
    fn writes_reads_and_deletes() {
        let key = w!("Software\\PerBlueTageTest");
        assert_eq!(read(key), None);
        write(key, "\"C:\\a b\\x.exe\"").unwrap();
        assert_eq!(read(key).as_deref(), Some("\"C:\\a b\\x.exe\""));
        delete(key).unwrap();
        delete(key).unwrap();
        assert_eq!(read(key), None);
        let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, key) };
        assert!(write(key, &"x".repeat(300)).is_err());
    }
}

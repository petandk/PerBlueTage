//! The menu shared by the tray icon and the widget.

use crate::settings::{INTERVALS, Settings, Style, Theme};
use crate::startup::State;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

pub const TOGGLE: usize = 1;
pub const LOCK: usize = 2;
pub const REFRESH: usize = 3;
pub const STARTUP: usize = 4;
pub const MOVE: usize = 5;
pub const EXIT: usize = 6;
pub const OPACITY: usize = 7;
/// Followed by the position in `THEMES`, `STYLES`, `INTERVALS` or the device list.
pub const THEME: usize = 10;
pub const STYLE: usize = 15;
pub const INTERVAL: usize = 20;
pub const DEVICE: usize = 100;

pub const THEMES: [(Theme, PCWSTR); 3] =
    [(Theme::System, w!("System")), (Theme::Light, w!("Light")), (Theme::Dark, w!("Dark"))];
pub const STYLES: [(Style, PCWSTR); 2] = [(Style::Classic, w!("Classic")), (Style::Modern, w!("Modern"))];

/// The choice arrives as WM_COMMAND.
pub fn show(hwnd: HWND, at: POINT, s: &Settings, devices: &[(String, String)], startup: State, can_move: bool) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        if fill(menu, s, devices, startup, can_move).is_ok() {
            // Both calls are needed for the menu to close when the user clicks elsewhere.
            let _ = SetForegroundWindow(hwnd);
            let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, at.x, at.y, None, hwnd, None);
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }
        // Also destroys the submenus.
        let _ = DestroyMenu(menu);
    }
}

unsafe fn fill(menu: HMENU, s: &Settings, devices: &[(String, String)], startup: State, can_move: bool) -> Result<()> {
    let checked = |on: bool| if on { MF_STRING | MF_CHECKED } else { MF_STRING };
    unsafe {
        AppendMenuW(menu, checked(s.visible), TOGGLE, w!("Show widget"))?;
        AppendMenuW(menu, checked(s.locked), LOCK, w!("Lock position"))?;
        AppendMenuW(menu, MF_SEPARATOR, 0, None)?;

        let sub = CreatePopupMenu()?;
        AppendMenuW(menu, MF_POPUP, sub.0 as usize, w!("Devices"))?;
        if devices.is_empty() {
            AppendMenuW(sub, MF_STRING | MF_GRAYED, 0, w!("No devices found yet"))?;
        }
        for (i, (id, name)) in devices.iter().enumerate() {
            // "&" would underline the next letter.
            AppendMenuW(sub, checked(!s.is_hidden(id)), DEVICE + i, &HSTRING::from(name.replace('&', "&&")))?;
        }
        let sub = CreatePopupMenu()?;
        AppendMenuW(menu, MF_POPUP, sub.0 as usize, w!("Theme"))?;
        for (i, (theme, name)) in THEMES.iter().enumerate() {
            AppendMenuW(sub, checked(s.theme == *theme), THEME + i, *name)?;
        }
        let sub = CreatePopupMenu()?;
        AppendMenuW(menu, MF_POPUP, sub.0 as usize, w!("Style"))?;
        for (i, (style, name)) in STYLES.iter().enumerate() {
            AppendMenuW(sub, checked(s.style == *style), STYLE + i, *name)?;
        }
        AppendMenuW(menu, MF_STRING, OPACITY, w!("Opacity..."))?;
        let sub = CreatePopupMenu()?;
        AppendMenuW(menu, MF_POPUP, sub.0 as usize, w!("Refresh every"))?;
        for (i, m) in INTERVALS.iter().enumerate() {
            let text = if *m == 1 { "1 minute".into() } else { format!("{m} minutes") };
            AppendMenuW(sub, checked(s.minutes == *m), INTERVAL + i, &HSTRING::from(text))?;
        }
        AppendMenuW(menu, MF_STRING, REFRESH, w!("Refresh now"))?;
        AppendMenuW(menu, MF_SEPARATOR, 0, None)?;

        match startup {
            State::DisabledInTaskManager => {
                AppendMenuW(menu, MF_STRING | MF_GRAYED, STARTUP, w!("Start with Windows (disabled in Task Manager)"))?
            }
            s => AppendMenuW(menu, checked(s == State::On), STARTUP, w!("Start with Windows"))?,
        }
        if can_move {
            AppendMenuW(menu, MF_STRING, MOVE, w!("Move to a safe folder..."))?;
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
        AppendMenuW(menu, MF_STRING, EXIT, w!("Exit"))
    }
}

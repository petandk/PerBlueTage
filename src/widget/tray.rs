//! Tray icon: a small battery drawn at run time, with the levels in its tooltip.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Result;

const ID: u32 = 1;

/// Adds the icon. Fails while Explorer is not running; TaskbarCreated follows later.
pub fn add(hwnd: HWND, message: u32, tip: &str, dark_icon: bool) -> bool {
    let Ok(icon) = icon(dark_icon) else { return false };
    let mut data = data(hwnd, tip);
    data.uFlags |= NIF_MESSAGE | NIF_ICON;
    data.uCallbackMessage = message;
    data.hIcon = icon;
    unsafe {
        // Explorer may still have the icon, e.g. if TaskbarCreated came for another reason.
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        let added = Shell_NotifyIconW(NIM_ADD, &data).as_bool();
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
        // Explorer keeps its own copy.
        let _ = DestroyIcon(icon);
        added
    }
}

pub fn set_tip(hwnd: HWND, tip: &str) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data(hwnd, tip));
    }
}

pub fn remove(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data(hwnd, ""));
    }
}

fn data(hwnd: HWND, tip: &str) -> NOTIFYICONDATAW {
    let mut d = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ID,
        uFlags: NIF_TIP | NIF_SHOWTIP,
        ..Default::default()
    };
    let limit = d.szTip.len() - 1;
    for (to, from) in d.szTip.iter_mut().take(limit).zip(tip.encode_utf16()) {
        *to = from;
    }
    d
}

fn icon(dark: bool) -> Result<HICON> {
    unsafe {
        let size = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()).max(16);
        let pixels = battery(size as usize, if dark { 0xFF1C1C1C } else { 0xFFFFFFFF });
        let mask = vec![0u8; (size as usize).div_ceil(16) * 2 * size as usize];
        let color = CreateBitmap(size, size, 1, 32, Some(pixels.as_ptr().cast()));
        let mask = CreateBitmap(size, size, 1, 1, Some(mask.as_ptr().cast()));
        let icon = CreateIconIndirect(&ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() });
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

/// A battery outline with a filled body, on a 16-unit grid.
fn battery(size: usize, ink: u32) -> Vec<u32> {
    let mut pixels = vec![0u32; size * size];
    let at = |units: f32| (units * size as f32 / 16.0).round() as usize;
    let mut fill = |x0: f32, y0: f32, x1: f32, y1: f32, color: u32| {
        for y in at(y0)..at(y1) {
            pixels[y * size + at(x0)..y * size + at(x1)].fill(color);
        }
    };
    fill(0.0, 4.0, 14.0, 12.0, ink);
    fill(1.0, 5.0, 13.0, 11.0, 0);
    fill(2.0, 6.0, 10.0, 10.0, ink);
    fill(14.0, 6.0, 16.0, 10.0, ink);
    pixels
}

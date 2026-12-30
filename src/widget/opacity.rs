//! A small window with a native slider for the card's opacity.

use crate::settings::MIN_OPACITY;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{COLOR_BTNFACE, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

const CLASS: PCWSTR = w!("PerBlueTageOpacity");
/// Missing from the windows crate; commctrl.h defines it as WM_USER.
const TBM_GETPOS: u32 = WM_USER;
static MESSAGE: AtomicU32 = AtomicU32::new(0);

/// Opens the slider near `at`, or brings it forward. Each change posts `message` to
/// `target`: opacity in wParam, and lParam 1 once the user lets go.
pub fn show(target: HWND, message: u32, opacity: u8, at: POINT) -> Result<()> {
    unsafe {
        if let Ok(open) = FindWindowW(CLASS, None) {
            let _ = SetForegroundWindow(open);
            return Ok(());
        }
        let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        });
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        // Fails harmlessly if it was registered before.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as isize as *mut _),
            ..Default::default()
        });
        let px = |v: i32| v * GetDpiForSystem() as i32 / 96;
        let (width, height) = (px(280), px(90));
        let mut area = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut area).cast()), Default::default());
        let x = at.x.min(area.right - width).max(area.left);
        let y = at.y.min(area.bottom - height).max(area.top);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST, CLASS, None, WS_POPUP | WS_CAPTION | WS_SYSMENU,
            x, y, width, height, None, None, Some(instance), None,
        )?;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, target.0 as isize);
        MESSAGE.store(message, Ordering::Relaxed);
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client)?;
        let slider = CreateWindowExW(
            Default::default(), TRACKBAR_CLASSW, None, WS_CHILD | WS_VISIBLE | WINDOW_STYLE(TBS_NOTICKS),
            px(8), (client.bottom - px(30)) / 2, client.right - px(16), px(30), Some(hwnd), None, Some(instance), None,
        )?;
        let range = MIN_OPACITY as isize | 100 << 16;
        SendMessageW(slider, TBM_SETRANGE, Some(WPARAM(1)), Some(LPARAM(range)));
        SendMessageW(slider, TBM_SETPOS, Some(WPARAM(1)), Some(LPARAM(opacity as isize)));
        set_title(hwnd, opacity as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(slider));
    }
    Ok(())
}

fn set_title(hwnd: HWND, opacity: isize) {
    let _ = unsafe { SetWindowTextW(hwnd, &HSTRING::from(format!("Opacity: {opacity}%"))) };
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_HSCROLL {
            let opacity = SendMessageW(HWND(lp.0 as *mut _), TBM_GETPOS, None, None).0;
            set_title(hwnd, opacity);
            let released = (wp.0 & 0xffff) as u32 == TB_ENDTRACK;
            let target = HWND(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut _);
            let message = MESSAGE.load(Ordering::Relaxed);
            let _ = PostMessageW(Some(target), message, WPARAM(opacity as usize), LPARAM(released as isize));
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

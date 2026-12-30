//! Desktop widget. The main thread sleeps in GetMessage until a Bluetooth event,
//! a user action or the refresh timer. Pass --log to trace activity to stderr.
#![windows_subsystem = "windows"]
#![allow(non_snake_case)] // The program is called PerBlueTage.

mod draw;
mod menu;
mod opacity;
mod relocate;
mod scan;
mod settings;
mod startup;
mod tray;

use scan::{Scan, Tile};
use draw::Look;
use settings::{INTERVALS, Settings, Theme};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::Win32::Devices::Bluetooth::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::Shell::NIN_SELECT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

const CLASS: PCWSTR = w!("PerBlueTage");
const WM_RESULT: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
const WM_OPACITY: u32 = WM_APP + 3;

const TIMER_POLL: usize = 1;
const TIMER_SOON: usize = 2;
const TIMER_LATER: usize = 3;
const TIMER_SETTLE: usize = 4;
const TIMER_RETRY: usize = 5;
const RETRY_MS: u32 = 60_000;

const MARGIN: i32 = 24;

#[derive(Default)]
struct App {
    log: Cell<bool>,
    /// `None` until the first scan finishes. The window stays hidden until then.
    tiles: RefCell<Option<Vec<Tile>>>,
    scanning: Cell<bool>,
    scan_again: Cell<bool>,
    settings: RefCell<Settings>,
    /// Every device seen in this run, for the menu: ID to name.
    known: RefCell<BTreeMap<String, String>>,
    /// The devices in the open menu, in order.
    listed: RefCell<Vec<(String, String)>>,
    /// Right and top edges, so the card grows to the left.
    anchor: Cell<POINT>,
    light: Cell<bool>,
    light_taskbar: Cell<bool>,
    tip: RefCell<String>,
    /// Lifted above the desktop while "Show desktop" is active.
    raised: Cell<bool>,
    /// Lets our own SetWindowPos bypass the "always at the bottom" rule.
    lifting: Cell<bool>,
    radio: Cell<Option<(HANDLE, HDEVNOTIFY)>>,
    taskbar_created: Cell<u32>,
}

thread_local!(static APP: App = App::default());

macro_rules! log {
    ($($t:tt)*) => { if APP.with(|a| a.log.get()) { eprintln!($($t)*) } };
}

fn main() -> windows::core::Result<()> {
    unsafe {
        let args: Vec<_> = std::env::args_os().collect();
        let moved_from = args.iter().position(|a| a == MOVED_FROM).and_then(|i| args.get(i + 1)).map(PathBuf::from);
        // Kept until exit, so a second copy closes itself. After a move, wait for the old one.
        let Some(_mutex) = single_instance(if moved_from.is_some() { 100 } else { 1 })? else { return Ok(()) };
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
        APP.with(|a| {
            a.log.set(std::env::args().any(|x| x == "--log"));
            let settings = Settings::load();
            a.anchor.set(settings.position.map_or_else(default_anchor, |(x, y)| POINT { x, y }));
            a.light.set(light_theme(settings.theme));
            a.light_taskbar.set(theme_value(w!("SystemUsesLightTheme")));
            *a.settings.borrow_mut() = settings;
            a.taskbar_created.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        });

        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let anchor = APP.with(|a| a.anchor.get());
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, CLASS, w!("PerBlueTage"), WS_POPUP,
            anchor.x - 1, anchor.y, 1, 1, None, None, Some(instance), None,
        )?;

        watch_radio(hwnd);
        // Tells us when a Bluetooth adapter is plugged in or enabled.
        let filter = DEV_BROADCAST_DEVICEINTERFACE_W {
            dbcc_size: size_of::<DEV_BROADCAST_DEVICEINTERFACE_W>() as u32,
            dbcc_devicetype: DBT_DEVTYP_DEVICEINTERFACE.0,
            dbcc_classguid: GUID_BTHPORT_DEVICE_INTERFACE,
            ..Default::default()
        };
        let _ = RegisterDeviceNotificationW(HANDLE(hwnd.0), (&raw const filter).cast(), DEVICE_NOTIFY_WINDOW_HANDLE);
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(foreground_changed), 0, 0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        if let Some(old) = moved_from {
            let removed = exe().is_some_and(|new| relocate::remove_old(&old, &new));
            log!("removed the old copy: {removed}");
        }
        add_tray(hwnd);
        start_polling(hwnd);
        refresh(hwnd, "start");

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_RESULT => {
                let tiles = Box::from_raw(lp.0 as *mut Result<Scan, String>);
                scan_done(hwnd, *tiles);
                return LRESULT(0);
            }
            WM_TIMER => {
                match wp.0 {
                    TIMER_POLL => refresh(hwnd, "poll"),
                    TIMER_SOON | TIMER_LATER => {
                        let _ = KillTimer(Some(hwnd), wp.0);
                        refresh(hwnd, "event");
                    }
                    // With nobody at the PC, a sleeping mouse will not have woken up.
                    TIMER_RETRY if idle_ms() > RETRY_MS => retry_later(hwnd),
                    TIMER_RETRY => {
                        let _ = KillTimer(Some(hwnd), wp.0);
                        refresh(hwnd, "retry");
                    }
                    TIMER_SETTLE => {
                        let _ = KillTimer(Some(hwnd), wp.0);
                        settle(hwnd);
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_DEVICECHANGE => {
                device_change(hwnd, wp.0 as u32, lp);
                return LRESULT(1);
            }
            WM_POWERBROADCAST if wp.0 as u32 == PBT_APMRESUMEAUTOMATIC => refresh_soon(hwnd, "resume"),
            // Dragging anywhere moves the widget.
            WM_NCHITTEST => {
                let locked = APP.with(|a| a.settings.borrow().locked);
                return LRESULT(if locked { HTCLIENT } else { HTCAPTION } as isize);
            }
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_NCLBUTTONDBLCLK => return LRESULT(0),
            WM_WINDOWPOSCHANGING => {
                let pos = &mut *(lp.0 as *mut WINDOWPOS);
                if !APP.with(|a| a.lifting.get() || a.raised.get()) {
                    pos.hwndInsertAfter = HWND_BOTTOM;
                    pos.flags &= !SWP_NOZORDER;
                }
            }
            WM_EXITSIZEMOVE => {
                let mut r = RECT::default();
                if GetWindowRect(hwnd, &mut r).is_ok() {
                    APP.with(|a| a.anchor.set(POINT { x: r.right, y: r.top }));
                    change(|s| s.position = Some((r.right, r.top)));
                }
            }
            WM_NCRBUTTONUP | WM_RBUTTONUP => {
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                show_menu(hwnd, p);
                return LRESULT(0);
            }
            WM_TRAY => {
                // Version 4 callbacks: the event is in lParam, the position in wParam.
                match lp.0 as u32 & 0xffff {
                    WM_CONTEXTMENU => {
                        let (x, y) = (wp.0 as u16 as i16, (wp.0 >> 16) as u16 as i16);
                        show_menu(hwnd, POINT { x: x.into(), y: y.into() });
                    }
                    NIN_SELECT => command(hwnd, menu::TOGGLE),
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_OPACITY => {
                let opacity = (wp.0 as u8).clamp(settings::MIN_OPACITY, 100);
                APP.with(|a| a.settings.borrow_mut().opacity = opacity);
                paint(hwnd, "opacity");
                // Save once, when the slider is released.
                if lp.0 != 0 {
                    change(|_| {});
                }
                return LRESULT(0);
            }
            WM_COMMAND => {
                command(hwnd, wp.0 & 0xffff);
                return LRESULT(0);
            }
            WM_SETTINGCHANGE => {
                update_theme(hwnd);
                let taskbar = theme_value(w!("SystemUsesLightTheme"));
                if APP.with(|a| a.light_taskbar.replace(taskbar)) != taskbar {
                    add_tray(hwnd);
                }
            }
            WM_DPICHANGED | WM_DISPLAYCHANGE => paint(hwnd, "display"),
            WM_DESTROY => {
                tray::remove(hwnd);
                unwatch_radio();
                PostQuitMessage(0);
                return LRESULT(0);
            }
            // Explorer restarted.
            m if m == APP.with(|a| a.taskbar_created.get()) => {
                log!("Explorer restarted");
                add_tray(hwnd);
                settle_soon(hwnd);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

// ---- Scanning ----

/// Scans on a short-lived thread, so a slow device never blocks the window.
fn refresh(hwnd: HWND, why: &str) {
    if APP.with(|a| a.scanning.replace(true)) {
        APP.with(|a| a.scan_again.set(true));
        return;
    }
    log!("scan: {why}");
    let target = hwnd.0 as usize;
    let hidden: Vec<String> =
        APP.with(|a| a.settings.borrow().hidden.iter().map(|(id, _)| id.clone()).collect());
    std::thread::spawn(move || {
        let result = Box::into_raw(Box::new(scan_or_demo(&hidden)));
        let hwnd = HWND(target as *mut _);
        unsafe {
            if PostMessageW(Some(hwnd), WM_RESULT, WPARAM(0), LPARAM(result as isize)).is_err() {
                drop(Box::from_raw(result));
            }
        }
    });
}

/// Debug builds accept --demo to show sample tiles, and --light for the light theme.
fn scan_or_demo(hidden: &[String]) -> Result<Scan, String> {
    #[cfg(debug_assertions)]
    if std::env::args().any(|a| a == "--demo") {
        return Ok(scan::demo());
    }
    scan::connected(hidden)
}

/// Waits for a burst of events to end. The second scan catches battery values
/// that Windows stores a little after the connection.
fn refresh_soon(hwnd: HWND, why: &str) {
    log!("event: {why}");
    unsafe {
        SetTimer(Some(hwnd), TIMER_SOON, 1_500, None);
        SetTimer(Some(hwnd), TIMER_LATER, 10_000, None);
    }
}

fn retry_later(hwnd: HWND) {
    unsafe { SetCoalescableTimer(Some(hwnd), TIMER_RETRY, RETRY_MS, None, 10_000) };
}

/// Time since the last keyboard or mouse input.
fn idle_ms() -> u32 {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        if GetLastInputInfo(&mut info).as_bool() { GetTickCount().wrapping_sub(info.dwTime) } else { 0 }
    }
}

fn scan_done(hwnd: HWND, result: Result<Scan, String>) {
    APP.with(|a| a.scanning.set(false));
    let again = APP.with(|a| a.scan_again.replace(false));
    match result {
        Ok(Scan { mut tiles, waiting }) => {
            if waiting {
                retry_later(hwnd);
            } else {
                let _ = unsafe { KillTimer(Some(hwnd), TIMER_RETRY) };
            }
            APP.with(|a| {
                let mut known = a.known.borrow_mut();
                known.extend(tiles.iter().map(|t| (t.id.clone(), t.name.clone())));
                // A device may have been hidden while the scan was running.
                tiles.retain(|t| !a.settings.borrow().is_hidden(&t.id));
            });
            let tiles = Some(tiles);
            if APP.with(|a| *a.tiles.borrow() != tiles) {
                log!("changed: {tiles:?}");
                APP.with(|a| *a.tiles.borrow_mut() = tiles);
                paint(hwnd, "battery");
                update_tip(hwnd);
            }
        }
        Err(e) => log!("scan failed: {e}"),
    }
    if again {
        refresh(hwnd, "queued");
    }
}

// ---- Bluetooth events ----

fn watch_radio(hwnd: HWND) {
    unwatch_radio();
    unsafe {
        let params = BLUETOOTH_FIND_RADIO_PARAMS { dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32 };
        let mut radio = HANDLE::default();
        let Ok(find) = BluetoothFindFirstRadio(&params, &mut radio) else {
            log!("no Bluetooth radio");
            return;
        };
        let _ = BluetoothFindRadioClose(find);
        let filter = DEV_BROADCAST_HANDLE {
            dbch_size: size_of::<DEV_BROADCAST_HANDLE>() as u32,
            dbch_devicetype: DBT_DEVTYP_HANDLE.0,
            dbch_handle: radio,
            ..Default::default()
        };
        match RegisterDeviceNotificationW(HANDLE(hwnd.0), (&raw const filter).cast(), DEVICE_NOTIFY_WINDOW_HANDLE) {
            Ok(n) => {
                log!("watching the Bluetooth radio");
                APP.with(|a| a.radio.set(Some((radio, n))));
            }
            Err(e) => {
                log!("no radio events: {e}");
                let _ = CloseHandle(radio);
            }
        }
    }
}

fn unwatch_radio() {
    if let Some((radio, notify)) = APP.with(|a| a.radio.take()) {
        unsafe {
            let _ = UnregisterDeviceNotification(notify);
            let _ = CloseHandle(radio);
        }
    }
}

unsafe fn device_change(hwnd: HWND, event: u32, lp: LPARAM) {
    // Broadcast to all windows when any device node appears or disappears.
    if event == DBT_DEVNODES_CHANGED {
        return refresh_soon(hwnd, "device list");
    }
    if lp.0 == 0 {
        return;
    }
    let kind = unsafe { (*(lp.0 as *const DEV_BROADCAST_HDR)).dbch_devicetype };
    if kind == DBT_DEVTYP_DEVICEINTERFACE {
        if event == DBT_DEVICEARRIVAL {
            watch_radio(hwnd);
        }
        return refresh_soon(hwnd, "adapter");
    }
    if kind != DBT_DEVTYP_HANDLE {
        return;
    }
    match event {
        // The handle must be closed, or Windows cannot remove the adapter.
        DBT_DEVICEQUERYREMOVE | DBT_DEVICEREMOVECOMPLETE => unwatch_radio(),
        DBT_CUSTOMEVENT => {
            let data = lp.0 as *const DEV_BROADCAST_HANDLE;
            let (guid, payload) = unsafe { ((*data).dbch_eventguid, (&raw const (*data).dbch_data).cast::<u8>()) };
            if guid == GUID_BLUETOOTH_HCI_EVENT {
                refresh_soon(hwnd, "connection");
            } else if guid == GUID_BLUETOOTH_RADIO_IN_RANGE {
                // Also sent for every device found during a search, so check for a real change.
                let info = unsafe { payload.cast::<BTH_RADIO_IN_RANGE>().read_unaligned() };
                let (now, before) = (info.deviceInfo.flags, info.previousDeviceFlags);
                if (now ^ before) & BDIF_CONNECTED != 0 {
                    refresh_soon(hwnd, "connected flag");
                }
            }
        }
        _ => {}
    }
}

// ---- Window ----

fn paint(hwnd: HWND, why: &str) {
    if !APP.with(|a| a.settings.borrow().visible) {
        return;
    }
    let Some(tiles) = APP.with(|a| a.tiles.borrow().clone()) else { return };
    let (anchor, look) = APP.with(|a| {
        let s = a.settings.borrow();
        (a.anchor.get(), Look { light: a.light.get(), style: s.style, opacity: s.opacity })
    });
    unsafe {
        let probe = RECT { left: anchor.x - 1, top: anchor.y, right: anchor.x, bottom: anchor.y + 1 };
        let monitor = MonitorFromRect(&probe, MONITOR_DEFAULTTONEAREST);
        let (mut dpi, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let size = draw::size(tiles.len(), dpi, look.style);
        // Stay inside the monitor, e.g. after a resolution change.
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut origin = POINT { x: anchor.x - size.cx, y: anchor.y };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let area = info.rcWork;
            origin.x = origin.x.min(area.right - size.cx).max(area.left);
            origin.y = origin.y.min(area.bottom - size.cy).max(area.top);
        }
        log!("paint: {why}");
        if let Err(e) = draw::draw(hwnd, &tiles, origin, dpi, look) {
            log!("paint failed: {e}");
        }
        if !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            settle(hwnd);
        }
    }
}

extern "system" fn foreground_changed(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    if let Ok(hwnd) = unsafe { FindWindowW(CLASS, None) } {
        settle_soon(hwnd);
    }
}

fn settle_soon(hwnd: HWND) {
    unsafe { SetTimer(Some(hwnd), TIMER_SETTLE, 150, None) };
}

/// Keeps the widget just above the desktop. "Show desktop" lifts the desktop over
/// normal windows, so follow it up, and go back to the bottom afterwards.
fn settle(hwnd: HWND) {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    unsafe {
        if APP.with(|a| a.raised.get()) {
            if desktop_above(hwnd).is_none() && !normal_window_below(hwnd) {
                return;
            }
            APP.with(|a| a.raised.set(false));
            let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, flags);
        }
        if let Some(desktop) = desktop_above(hwnd) {
            let after = GetWindow(desktop, GW_HWNDPREV).unwrap_or(HWND_TOP);
            APP.with(|a| a.lifting.set(true));
            let ok = SetWindowPos(hwnd, Some(after), 0, 0, 0, 0, flags).is_ok();
            APP.with(|a| {
                a.lifting.set(false);
                a.raised.set(ok);
            });
            log!("raised above the desktop: {ok}");
        }
    }
}

fn is_desktop(hwnd: HWND) -> bool {
    let mut name = [0u16; 16];
    let n = unsafe { GetClassNameW(hwnd, &mut name) } as usize;
    let name = String::from_utf16_lossy(&name[..n]);
    (name == "Progman" || name == "WorkerW") && unsafe { IsWindowVisible(hwnd) }.as_bool()
}

/// The highest desktop window above ours, if any.
fn desktop_above(hwnd: HWND) -> Option<HWND> {
    let mut found = None;
    let mut w = hwnd;
    while let Ok(up) = unsafe { GetWindow(w, GW_HWNDPREV) } {
        if is_desktop(up) {
            found = Some(up);
        }
        w = up;
    }
    found
}

fn normal_window_below(hwnd: HWND) -> bool {
    match unsafe { GetWindow(hwnd, GW_HWNDNEXT) } {
        Ok(next) => !is_desktop(next),
        Err(_) => false,
    }
}

// ---- Tray and menu ----

fn add_tray(hwnd: HWND) {
    let (tip, light) = APP.with(|a| (a.tip.borrow().clone(), a.light_taskbar.get()));
    let tip = if tip.is_empty() { "PerBlueTage".into() } else { tip };
    let added = tray::add(hwnd, WM_TRAY, &tip, light);
    log!("tray icon added: {added}");
}

fn update_tip(hwnd: HWND) {
    let tip = APP.with(|a| {
        let tiles = a.tiles.borrow();
        let lines: Vec<String> =
            tiles.iter().flatten().map(|t| format!("{}: {}{}", t.name, t.value(), if t.last_known() { " (last known)" } else { "" })).collect();
        if lines.is_empty() { "No devices connected".into() } else { lines.join("\n") }
    });
    if APP.with(|a| a.tip.replace(tip.clone())) != tip {
        tray::set_tip(hwnd, &tip);
    }
}

fn show_menu(hwnd: HWND, at: POINT) {
    // The menu runs its own message loop, so nothing may stay borrowed.
    let settings = APP.with(|a| a.settings.borrow().clone());
    let mut devices = APP.with(|a| a.known.borrow().clone());
    devices.extend(settings.hidden.iter().cloned());
    let mut devices: Vec<(String, String)> = devices.into_iter().collect();
    devices.sort_by_key(|(_, name)| name.to_lowercase());
    APP.with(|a| *a.listed.borrow_mut() = devices.clone());
    let exe = exe();
    let startup = exe.as_deref().map_or(startup::State::Off, startup::state);
    let can_move = match (&exe, relocate::target()) {
        (Some(exe), Some(target)) => !relocate::same(exe, &target),
        _ => false,
    };
    menu::show(hwnd, at, &settings, &devices, startup, can_move);
}

fn command(hwnd: HWND, id: usize) {
    log!("command: {id}");
    match id {
        menu::TOGGLE => {
            change(|s| s.visible = !s.visible);
            if APP.with(|a| a.settings.borrow().visible) {
                paint(hwnd, "shown");
            } else {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
        }
        menu::LOCK => change(|s| s.locked = !s.locked),
        menu::REFRESH => refresh(hwnd, "menu"),
        menu::STARTUP => {
            let Some(exe) = exe() else { return };
            let on = startup::state(&exe) == startup::State::On;
            if let Err(e) = startup::set(&exe, !on) {
                warn(hwnd, &format!("Could not change the startup setting.\n\n{e}"));
            }
        }
        menu::OPACITY => {
            let mut at = POINT::default();
            let _ = unsafe { GetCursorPos(&mut at) };
            let now = APP.with(|a| a.settings.borrow().opacity);
            if let Err(e) = opacity::show(hwnd, WM_OPACITY, now, at) {
                log!("no opacity window: {e}");
            }
        }
        menu::MOVE => move_to_safe_folder(hwnd),
        menu::EXIT => {
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        _ => {
            let theme = id.checked_sub(menu::THEME).and_then(|i| menu::THEMES.get(i));
            let style = id.checked_sub(menu::STYLE).and_then(|i| menu::STYLES.get(i));
            let minutes = id.checked_sub(menu::INTERVAL).and_then(|i| INTERVALS.get(i));
            let device =
                APP.with(|a| id.checked_sub(menu::DEVICE).and_then(|i| a.listed.borrow().get(i).cloned()));
            if let Some((theme, _)) = theme {
                change(|s| s.theme = *theme);
                update_theme(hwnd);
            } else if let Some((style, _)) = style {
                change(|s| s.style = *style);
                paint(hwnd, "style");
            } else if let Some(minutes) = minutes {
                change(|s| s.minutes = *minutes);
                start_polling(hwnd);
            } else if let Some(device) = device {
                toggle_device(hwnd, device);
            }
        }
    }
}

fn toggle_device(hwnd: HWND, device: (String, String)) {
    let hidden = APP.with(|a| a.settings.borrow().is_hidden(&device.0));
    change(|s| {
        if hidden {
            s.hidden.retain(|(id, _)| *id != device.0);
        } else {
            s.hidden.push(device.clone());
        }
    });
    if hidden {
        refresh(hwnd, "device shown");
    } else {
        APP.with(|a| {
            if let Some(tiles) = a.tiles.borrow_mut().as_mut() {
                tiles.retain(|t| t.id != device.0);
            }
        });
        paint(hwnd, "device hidden");
        update_tip(hwnd);
    }
}

fn move_to_safe_folder(hwnd: HWND) {
    let (Some(old), Some(new)) = (exe(), relocate::target()) else { return };
    let question = format!(
        "Move the widget to this folder and restart it?\n\n{}\n\nThe file in its current folder will be removed:\n{}",
        new.display(), old.display()
    );
    let answer = unsafe {
        MessageBoxW(Some(hwnd), &HSTRING::from(question), w!("PerBlueTage"), MB_OKCANCEL | MB_ICONQUESTION)
    };
    if answer == IDOK
        && let Err(e) = relocate_and_restart(&old, &new)
    {
        return warn(hwnd, &format!("The widget was not moved.\n\n{e}"));
    }
    if answer == IDOK {
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}

fn relocate_and_restart(old: &Path, new: &Path) -> Result<(), String> {
    let startup = startup::state(old);
    relocate::copy(old, new).map_err(|e| e.to_string())?;
    let mut start = std::process::Command::new(new);
    start.arg(MOVED_FROM).arg(old);
    if APP.with(|a| a.log.get()) {
        start.arg("--log");
    }
    start.spawn().map_err(|e| e.to_string())?;
    // Keep "Start with Windows" pointing at the program.
    if startup != startup::State::Off {
        startup::set(new, true)?;
    }
    Ok(())
}

fn warn(hwnd: HWND, text: &str) {
    unsafe { MessageBoxW(Some(hwnd), &HSTRING::from(text), w!("PerBlueTage"), MB_OK | MB_ICONWARNING) };
}

// ---- Settings ----

/// Changes the settings and saves them.
fn change(f: impl FnOnce(&mut Settings)) {
    APP.with(|a| {
        let mut s = a.settings.borrow_mut();
        f(&mut s);
        if let Err(e) = s.save()
            && a.log.get()
        {
            eprintln!("settings not saved: {e}");
        }
    });
}

fn start_polling(hwnd: HWND) {
    let ms = APP.with(|a| a.settings.borrow().minutes) * 60_000;
    // The tolerance lets Windows group this wake-up with others.
    unsafe { SetCoalescableTimer(Some(hwnd), TIMER_POLL, ms, None, ms / 10) };
}

fn update_theme(hwnd: HWND) {
    let light = light_theme(APP.with(|a| a.settings.borrow().theme));
    if APP.with(|a| a.light.replace(light)) != light {
        paint(hwnd, "theme");
    }
}

fn light_theme(theme: Theme) -> bool {
    #[cfg(debug_assertions)]
    if std::env::args().any(|a| a == "--light") {
        return true;
    }
    match theme {
        Theme::System => theme_value(w!("AppsUseLightTheme")),
        Theme::Light => true,
        Theme::Dark => false,
    }
}

fn theme_value(name: PCWSTR) -> bool {
    let (mut value, mut size) = (0u32, 4u32);
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), name,
            RRF_RT_REG_DWORD, None, Some((&raw mut value).cast()), Some(&mut size),
        )
    };
    r == ERROR_SUCCESS && value != 0
}

/// Top right of the primary monitor.
fn default_anchor() -> POINT {
    let mut area = RECT { right: 1280, ..Default::default() };
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut area).cast()), Default::default());
    }
    POINT { x: area.right - MARGIN, y: area.top + MARGIN }
}

// ---- Process ----

/// Passed to the new copy after a move, followed by the old path.
const MOVED_FROM: &str = "--moved-from";

fn exe() -> Option<PathBuf> {
    std::env::current_exe().ok()
}

/// `None` if another copy is still running after `tries` checks, 100 ms apart.
fn single_instance(tries: u32) -> windows::core::Result<Option<HANDLE>> {
    for i in 0..tries {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(100));
        }
        unsafe {
            let mutex = CreateMutexW(None, false, w!("Local\\PerBlueTage"))?;
            if GetLastError() != ERROR_ALREADY_EXISTS {
                return Ok(Some(mutex));
            }
            let _ = CloseHandle(mutex);
        }
    }
    Ok(None)
}

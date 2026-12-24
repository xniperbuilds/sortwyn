//! Quick Search box: where it opens (on the monitor under the mouse) and showing / hiding it.
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewWindow};
use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::settings::Settings;

fn work_area_under_mouse() -> (POINT, RECT) {
    unsafe {
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        (pt, mi.rcWork)
    }
}

/// Is a point on any monitor? (a saved "last" position from an unplugged screen is not)
fn on_a_monitor(x: i32, y: i32) -> bool {
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, 0 /* MONITOR_DEFAULTTONULL */);
        !mon.is_null()
    }
}

/// Physical top-left for the box, inside the work area of the monitor under the mouse.
pub fn position(mode: &str, last: Option<(i32, i32)>, w: i32, h: i32) -> (i32, i32) {
    let (pt, r) = work_area_under_mouse();
    let (aw, ah) = (r.right - r.left, r.bottom - r.top);
    let cx = r.left + aw / 2;
    let (x, y) = match mode {
        "center" => (cx - w / 2, r.top + (ah - h) / 2),
        "mouse" => (pt.x - w / 2, pt.y + 18),
        "bottom" => (cx - w / 2, r.bottom - h - 28),
        "last" => match last {
            Some((x, y)) if on_a_monitor(x + 20, y + 20) => return (x, y),
            _ => (cx - w / 2, r.top + ah * 18 / 100),
        },
        _ => (cx - w / 2, r.top + ah * 18 / 100), // "top"
    };
    // keep the whole box on screen
    (x.clamp(r.left, (r.right - w).max(r.left)), y.clamp(r.top, (r.bottom - h).max(r.top)))
}

pub fn show(app: &AppHandle) {
    let Some(win) = app.get_webview_window("quick") else { return };
    let s: Settings = app.state::<crate::AppState>().settings.lock().unwrap().clone();
    place(&win, &s);
    let _ = win.show();
    let _ = win.set_focus();
    let _ = win.emit("quick-open", ());
}

pub fn place(win: &WebviewWindow, s: &Settings) {
    let size = win.outer_size().unwrap_or(tauri::PhysicalSize::new(680, 420));
    let (x, y) = position(&s.quick_position, s.quick_last, size.width as i32, size.height as i32);
    let _ = win.set_position(PhysicalPosition::new(x, y));
}

pub fn toggle(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("quick") {
        if win.is_visible().unwrap_or(false) { let _ = win.hide(); } else { show(app); }
    }
}

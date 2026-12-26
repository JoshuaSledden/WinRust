//! window-controls: the commands a hotkey runs on the window in front, and the pure rules behind them.
//! The geometry and style decisions are pure functions (tested below, no Win32 calls); the commands here read
//! the live window and apply them. Kept apart from the hotkey plumbing in `main.rs` (ADR-0001).

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// The styles that make a window "framed": the caption (title bar and its border) and the resize frame.
const FRAME: u32 = WS_CAPTION | WS_THICKFRAME;
/// Opacity a window is given when made transparent, of 255.
const TRANSPARENT_ALPHA: u8 = 200;

/// The style with the frame removed: no title bar, no resize border.
pub(crate) fn borderless_style(style: u32) -> u32 {
    style & !FRAME
}

/// Stretch `win` to fill the monitor's work area on one axis, keeping its size and its centre on the other.
/// `vertical` fills the height ("maximize vertically"), otherwise the width.
pub(crate) fn fill_axis(win: RECT, mon: RECT, vertical: bool) -> RECT {
    if vertical {
        let w = (win.right - win.left).clamp(1, mon.right - mon.left);
        let cx = win.left + (win.right - win.left) / 2;
        let left = (cx - w / 2).clamp(mon.left, mon.right - w);
        RECT { left, top: mon.top, right: left + w, bottom: mon.bottom }
    } else {
        let h = (win.bottom - win.top).clamp(1, mon.bottom - mon.top);
        let cy = win.top + (win.bottom - win.top) / 2;
        let top = (cy - h / 2).clamp(mon.top, mon.bottom - h);
        RECT { left: mon.left, top, right: mon.right, bottom: top + h }
    }
}

/// The window's own size, centred in the monitor's work area (shrunk to fit when it is larger).
pub(crate) fn centred(win: RECT, mon: RECT) -> RECT {
    let w = (win.right - win.left).min(mon.right - mon.left);
    let h = (win.bottom - win.top).min(mon.bottom - mon.top);
    let left = mon.left + (mon.right - mon.left - w) / 2;
    let top = mon.top + (mon.bottom - mon.top - h) / 2;
    RECT { left, top, right: left + w, bottom: top + h }
}

// --- The commands a hotkey runs (live Win32) ----------------------------------------------------

/// hwnd -> the style it had before we made it borderless, so the toggle can put it back.
static BORDERLESS_SAVED: LazyLock<Mutex<HashMap<isize, u32>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// The hwnds we made transparent, so the toggle knows which way to go.
static MADE_TRANSPARENT: LazyLock<Mutex<HashSet<isize>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// The monitor's work area (the screen minus the taskbar and bars), in physical pixels.
pub(crate) unsafe fn work_area(hwnd: HWND) -> RECT {
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut info) == 0 {
            let mut r = std::mem::zeroed();
            GetWindowRect(hwnd, &mut r);
            return r;
        }
        info.rcWork
    }
}

fn apply_rect(hwnd: HWND, r: RECT) {
    unsafe {
        SetWindowPos(hwnd, HWND_TOP, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// Remove the window's frame (title bar and resize border), or put it back.
pub(crate) unsafe fn toggle_borderless(hwnd: HWND) {
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let restore = {
            let mut saved = BORDERLESS_SAVED.lock().unwrap_or_else(|e| e.into_inner());
            match saved.remove(&(hwnd as isize)) {
                Some(orig) => Some(orig),
                None => {
                    saved.insert(hwnd as isize, style);
                    None
                }
            }
        };
        SetWindowLongW(hwnd, GWL_STYLE, restore.unwrap_or_else(|| borderless_style(style)) as i32);
        // SWP_FRAMECHANGED: Windows repaints the frame only when asked, and only then takes the caption's place back
        SetWindowPos(hwnd, HWND_TOP, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// Fill the monitor's height (or width), keeping the window's size and centre on the other axis.
pub(crate) unsafe fn maximize_axis(hwnd: HWND, vertical: bool) {
    unsafe {
        let mon = work_area(hwnd);
        let mut win = std::mem::zeroed();
        GetWindowRect(hwnd, &mut win);
        apply_rect(hwnd, fill_axis(win, mon, vertical));
    }
}

/// Put the window's centre over the monitor's work-area centre, same size.
pub(crate) unsafe fn center(hwnd: HWND) {
    unsafe {
        let mon = work_area(hwnd);
        let mut win = std::mem::zeroed();
        GetWindowRect(hwnd, &mut win);
        apply_rect(hwnd, centred(win, mon));
    }
}

/// Raise above (or release below) every other window.
pub(crate) unsafe fn toggle_always_on_top(hwnd: HWND) {
    unsafe {
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let insert = if ex & WS_EX_TOPMOST != 0 { HWND_NOTOPMOST } else { HWND_TOPMOST };
        SetWindowPos(hwnd, insert, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// Make the window see-through, or back to normal.
pub(crate) unsafe fn toggle_transparency(hwnd: HWND) {
    unsafe {
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let make_normal = {
            let mut made = MADE_TRANSPARENT.lock().unwrap_or_else(|e| e.into_inner());
            if made.remove(&(hwnd as isize)) {
                true
            } else {
                made.insert(hwnd as isize);
                false
            }
        };
        if make_normal {
            SetWindowLongW(hwnd, GWL_EXSTYLE, (ex & !WS_EX_LAYERED) as i32);
            SetWindowPos(hwnd, HWND_TOP, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        } else {
            SetWindowLongW(hwnd, GWL_EXSTYLE, (ex | WS_EX_LAYERED) as i32);
            SetLayeredWindowAttributes(hwnd, 0, TRANSPARENT_ALPHA, LWA_ALPHA);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rt: i32, b: i32) -> RECT {
        RECT { left: l, top: t, right: rt, bottom: b }
    }

    #[test]
    fn borderless_strips_the_caption_and_resize_frame() {
        let framed = WS_CAPTION | WS_THICKFRAME | 0x1000_0000; // plus an unrelated style bit
        assert_eq!(borderless_style(framed), framed & !(WS_CAPTION | WS_THICKFRAME));
        assert_eq!(borderless_style(WS_CAPTION | WS_THICKFRAME), 0, "nothing but the frame left");
        assert_eq!(borderless_style(0x1000_0000), 0x1000_0000, "unrelated bits kept");
    }

    #[test]
    fn fill_vertical_spans_the_work_area_and_keeps_the_width_centred() {
        let mon = r(0, 0, 1920, 1040);
        let win = r(100, 200, 500, 600); // 400x400, centre x = 300
        let out = fill_axis(win, mon, true);
        assert_eq!((out.top, out.bottom), (0, 1040), "the full work-area height");
        assert_eq!(out.right - out.left, 400, "width kept");
        assert_eq!(out.left, 100, "centred on the old centre (300 - 200)");
    }

    #[test]
    fn fill_horizontal_spans_the_work_area_and_keeps_the_height() {
        let mon = r(0, 0, 1920, 1040);
        let win = r(100, 200, 500, 600); // 400x400, centre y = 400
        let out = fill_axis(win, mon, false);
        assert_eq!((out.left, out.right), (0, 1920), "the full work-area width");
        assert_eq!(out.bottom - out.top, 400, "height kept");
        assert_eq!(out.top, 200, "centred on the old centre (400 - 200)");
    }

    #[test]
    fn fill_keeps_a_window_wider_than_the_monitor_on_screen() {
        let mon = r(0, 0, 800, 600);
        let win = r(-100, 0, 1000, 300); // wider than the monitor
        let out = fill_axis(win, mon, true);
        assert_eq!(out.right - out.left, 800, "shrunk to the monitor width");
        assert_eq!(out.left, 0);
    }

    #[test]
    fn centred_puts_the_window_in_the_middle() {
        let mon = r(0, 0, 1920, 1040);
        let out = centred(r(0, 0, 400, 300), mon);
        assert_eq!(out.left, (1920 - 400) / 2);
        assert_eq!(out.top, (1040 - 300) / 2);
        assert_eq!((out.right - out.left, out.bottom - out.top), (400, 300), "size kept");
    }

    #[test]
    fn centred_shrinks_a_window_bigger_than_the_monitor() {
        let out = centred(r(0, 0, 1200, 900), r(0, 0, 800, 600));
        assert_eq!((out.right - out.left, out.bottom - out.top), (800, 600));
        assert_eq!((out.left, out.top), (0, 0));
    }
}

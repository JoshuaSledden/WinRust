//! window-controls: turns configurable global hotkeys into commands on the window in front.
//!
//! A hidden daemon window (winrust_common::shortcuts pattern B) registers the hotkeys and applies each one to
//! GetForegroundWindow(): borderless, maximize vertically/horizontally, always on top, centre, transparency.
//! The commands and the geometry behind them live in `commands`; this file is the hotkey plumbing.
//!
//! Run it and the hotkeys work until the process ends. The bindings are customised in rust-shortcuts (the
//! "window-controls" group); a change applies at once on the broadcast message, or within a few seconds via the
//! reload timer.

use std::{mem, ptr::{null, null_mut}};
use windows_sys::Win32::{
    Foundation::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
    UI::{Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey}, WindowsAndMessaging::*},
};

mod commands;

/// RegisterHotKey's "do not auto-repeat" flag.
const MOD_NOREPEAT: u32 = 0x4000;
/// Re-reads the shortcuts now and then, in case the broadcast message is ever missed.
const RELOAD_TIMER: usize = 1;
const RELOAD_MS: u32 = 5000;
const CLASS: &str = "WinRustWindowControls";
const MUTEX: &str = r"Local\WinRust.WindowControls";

/// The hotkeys this plugin owns, in registration-id order (ids start at 1; 0 is never delivered).
const ACTIONS: [(i32, winrust_common::shortcuts::Action); 6] = [
    (1, winrust_common::shortcuts::Action::WinBorderless),
    (2, winrust_common::shortcuts::Action::WinMaxVert),
    (3, winrust_common::shortcuts::Action::WinMaxHoriz),
    (4, winrust_common::shortcuts::Action::WinAlwaysOnTop),
    (5, winrust_common::shortcuts::Action::WinCenter),
    (6, winrust_common::shortcuts::Action::WinTransparency),
];

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn main() {
    unsafe {
        SetProcessDPIAware(); // physical-pixel rects on scaled displays
        // One instance only: a second one could not register the same hotkeys and would sit there doing nothing.
        // The raw handle is never closed, so the mutex lives exactly as long as this process does.
        let name = wide(MUTEX);
        let _instance = CreateMutexW(null(), 0, name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }

        let class = wide(CLASS);
        let inst = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        // Top-level but never shown, and a tool window: no taskbar button, no Alt+Tab entry.
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), null(), WS_POPUP, 0, 0, 0, 0, null_mut(), null_mut(), inst, null());
        if hwnd.is_null() {
            return;
        }
        winrust_common::shortcuts::allow_broadcast(hwnd as _); // the broadcast survives UIPI when this runs elevated
        sync_hotkeys(hwnd);
        SetTimer(hwnd, RELOAD_TIMER, RELOAD_MS, None); // safety net for the reload broadcast
        let mut msg: MSG = mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_HOTKEY => {
                dispatch(wp as i32, hwnd);
                0
            }
            WM_TIMER if wp == RELOAD_TIMER => {
                sync_hotkeys(hwnd);
                0
            }
            m if m == winrust_common::shortcuts::msg() => {
                winrust_common::shortcuts::reload();
                sync_hotkeys(hwnd);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// (Re)registers every action's current hotkey. Called at start, on the shortcuts broadcast, and on the timer.
unsafe fn sync_hotkeys(hwnd: HWND) {
    unsafe {
        let table = winrust_common::shortcuts::snapshot();
        for &(id, action) in &ACTIONS {
            UnregisterHotKey(hwnd, id);
            let s = table[action as usize];
            if !s.is_none() {
                RegisterHotKey(hwnd, id, s.mods | MOD_NOREPEAT, s.vk);
            }
        }
    }
}

/// Runs the command bound to `id` on the window in front (never on our own hidden window).
unsafe fn dispatch(id: i32, me: HWND) {
    unsafe {
        let target = GetForegroundWindow();
        if target.is_null() || target == me {
            return;
        }
        match id {
            1 => commands::toggle_borderless(target),
            2 => commands::maximize_axis(target, true),
            3 => commands::maximize_axis(target, false),
            4 => commands::toggle_always_on_top(target),
            5 => commands::center(target),
            6 => commands::toggle_transparency(target),
            _ => {}
        }
    }
}

//! Puts our windows between the wallpaper and the desktop icons, and finds out what is covered.
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::{Dwm::*, Gdi::*};
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn monitors() -> Vec<RECT> {
    #[cfg(feature = "fake-monitors")]
    if let Ok(s) = std::fs::read_to_string("monitors.txt") {
        return s.lines().map(|l| l.split_whitespace().map(|n| n.parse().unwrap()).collect::<Vec<i32>>())
            .map(|n| RECT { left: n[0], top: n[1], right: n[2], bottom: n[3] }).collect();
    }
    unsafe extern "system" fn add(_: HMONITOR, _: HDC, r: *mut RECT, list: LPARAM) -> BOOL {
        (*(list.0 as *mut Vec<RECT>)).push(*r);
        TRUE
    }
    let mut v: Vec<RECT> = vec![];
    unsafe { let _ = EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut v as *mut _ as isize)); }
    v
}

/// Returns false while the desktop isn't there yet (early in the login, or Explorer is restarting).
pub unsafe fn attach(hwnd: HWND, r: RECT) -> bool {
    let Ok(progman) = FindWindowW(w!("Progman"), None) else { return false };
    // Undocumented but long-standing: asks Explorer to give the wallpaper its own window.
    SendMessageTimeoutW(progman, 0x052C, WPARAM(0xD), LPARAM(1), SMTO_NORMAL, 1000, None);

    // Windows 11 24H2 and later keep the icons and the wallpaper as children of Progman.
    let icons = FindWindowExW(progman, None, w!("SHELLDLL_DefView"), None).ok();
    let modern = GetWindowLongPtrW(progman, GWL_EXSTYLE) as u32 & WS_EX_NOREDIRECTIONBITMAP.0 != 0;
    let (parent, above) = if let (true, Some(icons)) = (modern, icons) {
        (progman, icons)
    } else {
        unsafe extern "system" fn find(h: HWND, out: LPARAM) -> BOOL {
            if FindWindowExW(h, None, w!("SHELLDLL_DefView"), None).is_ok() {
                if let Ok(worker) = FindWindowExW(None, h, w!("WorkerW"), None) { *(out.0 as *mut Option<HWND>) = Some(worker); }
            }
            TRUE
        }
        let mut worker: Option<HWND> = None;
        let _ = EnumWindows(Some(find), LPARAM(&mut worker as *mut _ as isize));
        match (worker, icons) {
            (Some(w), _) => (w, HWND_TOP),
            (None, Some(icons)) => (progman, icons),
            _ => return false,
        }
    };
    SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_CHILD | WS_DISABLED).0 as isize);
    let _ = SetParent(hwnd, parent);
    if GetAncestor(hwnd, GA_PARENT) != parent {
        crate::config::log("Explorer did not accept the wallpaper window; trying again");
        return false;
    }
    // This has to come after SetParent. Windows 11 24H2+ only shows our drawing if the window becomes layered
    // while it is already a child; a window that was layered before the move stays invisible.
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
    if let Err(e) = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA) { crate::config::log(&format!("layered: {e}")) }
    let mut p = [POINT { x: r.left, y: r.top }];
    MapWindowPoints(None, parent, &mut p);
    if SetWindowPos(hwnd, above, p[0].x, p[0].y, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW).is_err() { return false }
    if modern {
        if let Ok(old) = FindWindowExW(progman, None, w!("WorkerW"), None) {
            let _ = SetWindowPos(old, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
    crate::config::log(&format!("on the desktop ({} layout), {}x{} at {},{}", if modern { "24H2" } else { "classic" }, r.right - r.left, r.bottom - r.top, r.left, r.top));
    true
}

/// For each monitor: is the wallpaper hidden there? True behind a full-screen or maximised window, and also
/// when several windows (for example two snapped halves) cover it together.
pub fn covered(monitors: &[RECT]) -> Vec<bool> {
    struct Scan { active: HWND, windows: Vec<RECT> }
    unsafe extern "system" fn look(h: HWND, p: LPARAM) -> BOOL {
        let s = &mut *(p.0 as *mut Scan);
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() { return TRUE }
        // Overlays (taskbar tools, mouse software) often span the screen but are see-through. The window in use
        // is taken at its word, because some games have such a style as well.
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let overlay = if h == s.active { WS_EX_TRANSPARENT } else { WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW };
        if ex & overlay.0 != 0 { return TRUE }
        let mut cloaked = 0u32; // on another virtual desktop, or a suspended Store app
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        if cloaked != 0 { return TRUE }
        let mut name = [0u16; 32];
        let n = GetClassNameW(h, &mut name) as usize;
        if ["Progman", "WorkerW"].contains(&String::from_utf16_lossy(&name[..n]).as_str()) { return TRUE }
        let mut r = RECT::default();
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, 16).is_ok() || GetWindowRect(h, &mut r).is_ok() { s.windows.push(r) }
        TRUE
    }
    let mut s = Scan { active: unsafe { GetForegroundWindow() }, windows: vec![] };
    unsafe { let _ = EnumWindows(Some(look), LPARAM(&mut s as *mut _ as isize)); }
    monitors.iter().map(|m| hidden(m, &s.windows)).collect()
}
/// Looks at 24 x 24 points; the taskbar and small gaps may stay open.
fn hidden(m: &RECT, windows: &[RECT]) -> bool {
    const N: i32 = 24;
    let at = |a: i32, b: i32, i: i32| a + (b - a) * (2 * i + 1) / (2 * N);
    let open = (0..N * N).filter(|i| {
        let (x, y) = (at(m.left, m.right, i % N), at(m.top, m.bottom, i / N));
        !windows.iter().any(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
    }).count();
    open * 100 <= (N * N) as usize * 6
}

#[cfg(test)]
mod tests {
    use super::*;
    fn r(left: i32, top: i32, right: i32, bottom: i32) -> RECT { RECT { left, top, right, bottom } }
    #[test]
    fn covering() {
        let (main, left) = (r(0, 0, 2560, 1440), r(-1920, 0, 0, 1200));
        assert!(hidden(&main, &[r(0, 0, 2560, 1440)]), "full screen");
        assert!(hidden(&main, &[r(0, 0, 2560, 1392)]), "maximised above a taskbar");
        assert!(hidden(&main, &[r(0, 0, 1280, 1392), r(1280, 0, 2560, 1392)]), "two snapped halves");
        assert!(!hidden(&main, &[r(0, 0, 1280, 1392)]), "one half");
        assert!(!hidden(&left, &[r(0, 0, 2560, 1440)]), "full screen on the other monitor");
        assert!(!hidden(&main, &[]));
    }
}

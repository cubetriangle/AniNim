//! Where the window opens: the place it had when it was closed, brought back onto a screen that
//! is there. The first time, maximised.
//!
//! It is kept in `window.json`, in pixels of the whole desktop, beside the preferences.
use serde::{Deserialize, Serialize};

/// Left, top, right, bottom.
pub type Area = [i32; 4];

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Place {
    pub maximized: bool,
    /// The window, or for a maximised one the size and place it goes back to.
    pub rect: Area,
    /// The monitor it was on.
    pub on: Area,
}

/// Size of the window when it is not maximised, in points, until the user gives it another.
pub const RESTORED: [f32; 2] = [1600.0, 950.0];

#[cfg(any(windows, test))]
mod settle {
    use super::*;

    fn overlap(a: Area, b: Area) -> i64 {
        let side = |i: usize| (a[i + 2].min(b[i + 2]) - a[i].max(b[i])).max(0) as i64;
        side(0) * side(1)
    }
    /// The screen that shows the most of an area, if any shows some of it.
    fn best(r: Area, screens: &[Area]) -> Option<usize> {
        (0..screens.len()).filter(|i| overlap(r, screens[*i]) > 0).max_by_key(|i| (overlap(r, screens[*i]), std::cmp::Reverse(*i)))
    }
    /// Mostly on screen (a window may straddle two), its title bar within reach.
    fn visible(r: Area, screens: &[Area]) -> bool {
        let whole = (r[2] - r[0]) as i64 * (r[3] - r[1]) as i64;
        let title = [r[0], r[1], r[2], r[1] + 40];
        screens.iter().map(|s| overlap(r, *s)).sum::<i64>() * 4 >= whole * 3 && screens.iter().any(|s| overlap(title, *s) >= 100 * 20)
    }
    fn centred(size: [i32; 2], s: Area) -> Area {
        let [w, h] = [0, 1].map(|i| size[i].min((s[i + 2] - s[i]) * 9 / 10));
        let (x, y) = ((s[0] + s[2] - w) / 2, (s[1] + s[3] - h) / 2);
        [x, y, x + w, y + h]
    }
    /// Where to open, given the screens there are now (the main one first, without their
    /// taskbars) and the size for a window that has none yet. The last value is the screen.
    pub fn settle(saved: Option<Place>, screens: &[Area], size: [i32; 2]) -> (Place, Area) {
        let main = screens[0];
        let Some(p) = saved.filter(|p| p.rect[2] - p.rect[0] >= 200 && p.rect[3] - p.rect[1] >= 200) else {
            let s = saved.and_then(|p| best(p.on, screens)).map_or(main, |i| screens[i]);
            return (Place { maximized: saved.map_or(true, |p| p.maximized), rect: centred(size, s), on: s }, s);
        };
        let r = p.rect;
        if p.maximized {
            let s = best(p.on, screens).map_or(main, |i| screens[i]);
            let stays = visible(r, screens) && best(r, screens).map(|i| screens[i]) == Some(s);
            return (Place { rect: if stays { r } else { centred([r[2] - r[0], r[3] - r[1]], s) }, ..p }, s);
        }
        let s = best(r, screens).map_or(main, |i| screens[i]);
        if visible(r, screens) { return (p, s) }
        // Its size as far as the screen allows, at the nearest place inside it.
        let [w, h] = [0, 1].map(|i| (r[i + 2] - r[i]).min(s[i + 2] - s[i]));
        let (x, y) = (r[0].clamp(s[0], s[2] - w), r[1].clamp(s[1], s[3] - h));
        (Place { rect: [x, y, x + w, y + h], ..p }, s)
    }
}

#[cfg(windows)]
pub use win::*;
#[cfg(windows)]
mod win {
    use super::*;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, MonitorFromRect, MonitorFromWindow, HDC, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const PRIMARY: u32 = 1;
    fn area(r: RECT) -> Area { [r.left, r.top, r.right, r.bottom] }
    fn info(m: HMONITOR) -> Option<MONITORINFO> {
        // SAFETY: the structure is plain data, filled in by the call.
        unsafe {
            let mut i: MONITORINFO = std::mem::zeroed();
            i.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            (GetMonitorInfoW(m, &mut i) != 0).then_some(i)
        }
    }
    fn dpi(m: HMONITOR) -> i32 {
        let (mut x, mut y) = (96, 96);
        // SAFETY: two numbers of ours, filled in by the call.
        unsafe { GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y) };
        x.max(96) as i32
    }
    /// What the taskbar leaves of each monitor, the main one first, and the scale of that one.
    fn screens() -> (Vec<Area>, i32) {
        unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
            let list = &mut *(list as *mut Vec<(bool, Area, i32)>);
            if let Some(i) = info(m) { list.push((i.dwFlags & PRIMARY == 0, area(i.rcWork), dpi(m))) }
            1
        }
        let mut list: Vec<(bool, Area, i32)> = vec![];
        // SAFETY: the list outlives the call, which only runs `each`.
        unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut list as *mut _ as LPARAM) };
        list.sort_by_key(|m| m.0);
        let scale = list.first().map_or(96, |m| m.2);
        (list.into_iter().map(|m| m.1).collect(), scale)
    }
    fn file() -> Option<std::path::PathBuf> { Some(crate::prefs::data_dir()?.join("window.json")) }

    /// Where the window opens this time, and its screen. Worked out once: the logo shows there first.
    pub fn opening() -> Option<(Place, Area)> {
        static AT: OnceLock<Option<(Place, Area)>> = OnceLock::new();
        *AT.get_or_init(|| {
            let saved = file().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok());
            let (list, dpi) = screens();
            (!list.is_empty()).then(|| settle::settle(saved, &list, RESTORED.map(|v| (v * dpi as f32 / 96.0) as i32)))
        })
    }
    /// Pixels per 96 points of the monitor an area is on.
    pub fn scale(a: Area) -> i32 {
        let r = RECT { left: a[0], top: a[1], right: a[2], bottom: a[3] };
        // SAFETY: a structure of ours, read by the call.
        dpi(unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) })
    }
    /// The whole monitor an area is on, its taskbar included.
    pub fn monitor(a: Area) -> Area {
        let r = RECT { left: a[0], top: a[1], right: a[2], bottom: a[3] };
        // SAFETY: a structure of ours, read by the call.
        info(unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) }).map_or(a, |i| area(i.rcMonitor))
    }
    pub fn handle(w: &impl HasWindowHandle) -> Option<HWND> {
        let RawWindowHandle::Win32(h) = w.window_handle().ok()?.as_raw() else { return None };
        Some(h.hwnd.get() as HWND)
    }
    /// Put the window, still hidden, where it opens.
    pub fn open(w: HWND) {
        let Some((p, _)) = opening() else { return };
        let [l, t, r, b] = p.rect;
        // SAFETY: plain calls on this process's own window.
        unsafe {
            // Twice: reaching a monitor of another scale resizes the window.
            for _ in 0..2 { SetWindowPos(w, std::ptr::null_mut(), l, t, r - l, b - t, SWP_NOZORDER | SWP_NOACTIVATE); }
            if p.maximized { ShowWindow(w, SW_SHOWMAXIMIZED); }
        }
    }
    /// Keep the place of the window for the next time.
    pub fn remember(frame: &eframe::Frame) {
        let (Some(w), Some(file)) = (handle(frame), file()) else { return };
        // SAFETY: plain calls on this process's own window, with structures of ours.
        let place = unsafe {
            let mut p: WINDOWPLACEMENT = std::mem::zeroed();
            p.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
            if GetWindowPlacement(w, &mut p) == 0 { return }
            let Some(on) = info(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST)) else { return };
            let minimized = IsIconic(w) != 0;
            let maximized = IsZoomed(w) != 0 || minimized && p.flags & WPF_RESTORETOMAXIMIZED != 0;
            let mut rect: RECT = std::mem::zeroed();
            // As it is on screen: Windows' "normal" place leaves out one snapped to a side.
            if maximized || minimized || GetWindowRect(w, &mut rect) == 0 {
                // Counted from the corner the taskbar leaves free, not from the monitor's.
                rect = p.rcNormalPosition;
                let (x, y) = info(MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST)).map_or((0, 0), |i| (i.rcWork.left - i.rcMonitor.left, i.rcWork.top - i.rcMonitor.top));
                rect = RECT { left: rect.left + x, top: rect.top + y, right: rect.right + x, bottom: rect.bottom + y };
            }
            Place { maximized, rect: area(rect), on: area(on.rcMonitor) }
        };
        if let Ok(text) = serde_json::to_string(&place) { let _ = std::fs::write(file, text); }
    }
}
#[cfg(not(windows))]
pub fn remember(_: &eframe::Frame) {}

#[cfg(test)]
mod tests {
    use super::{settle::settle, Area, Place};
    const MAIN: Area = [0, 0, 2560, 1392];
    const RIGHT: Area = [2560, 0, 4480, 1032];
    const SIZE: [i32; 2] = [1600, 950];
    fn at(rect: Area) -> Place { Place { maximized: false, rect, on: MAIN } }
    fn inside(r: Area, s: Area) -> bool { r[0] >= s[0] && r[1] >= s[1] && r[2] <= s[2] && r[3] <= s[3] }

    #[test]
    fn the_first_window_fills_the_main_screen() {
        let (p, s) = settle(None, &[MAIN, RIGHT], SIZE);
        assert!(p.maximized && s == MAIN);
        assert_eq!(p.rect, [480, 221, 2080, 1171]);
        // Smaller than its screen once restored, whatever the screen.
        let (p, s) = settle(None, &[[0, 0, 1280, 680]], SIZE);
        assert!(inside(p.rect, s) && p.rect[2] - p.rect[0] == 1152, "{p:?}");
    }
    #[test]
    fn the_window_comes_back_where_it_was() {
        for r in [[100, 80, 1500, 900], [2700, 50, 4000, 900], [2000, 100, 3200, 900], [-8, 0, 1288, 1400]] {
            assert_eq!(settle(Some(at(r)), &[MAIN, RIGHT], SIZE).0.rect, r);
        }
        // Maximised, it goes back to the screen it filled, even if its restored place is elsewhere.
        let p = Place { maximized: true, rect: [100, 80, 1500, 900], on: [2560, 0, 4480, 1080] };
        let (q, s) = settle(Some(p), &[MAIN, RIGHT], SIZE);
        assert!(q.maximized && s == RIGHT && inside(q.rect, RIGHT), "{q:?}");
    }
    #[test]
    fn a_window_of_a_missing_screen_opens_on_one_that_is_there() {
        for r in [[2700, 50, 4000, 900], [-1900, 300, -200, 1000], [100, 3000, 1500, 3900], [2500, 100, 3900, 900], [100, -500, 1500, 700], [0, 0, 5000, 3000]] {
            let (p, s) = settle(Some(at(r)), &[MAIN], SIZE);
            assert!(s == MAIN && inside(p.rect, MAIN) && !p.maximized, "{r:?} {p:?}");
        }
        let p = Place { maximized: true, rect: [2700, 50, 4000, 900], on: RIGHT };
        let (q, s) = settle(Some(p), &[MAIN], SIZE);
        assert!(q.maximized && s == MAIN && inside(q.rect, MAIN));
        // A file that makes no sense gives the usual size.
        assert_eq!(settle(Some(at([5, 5, 5, 5])), &[MAIN], SIZE).0.rect, [480, 221, 2080, 1171]);
    }
}

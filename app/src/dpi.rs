//! Keeping gestures steady when the window's scale changes under them.
//!
//! egui keeps pointer positions in points. When the window lands on a monitor with another
//! scale (or the system scale changes) while a button is held, the next position is converted
//! at the new scale while the press origin and the last position are still at the old one: the
//! drag jumps, a stroke draws a line to nowhere, and the whole layout reflows under the pen.
//!
//! So while any button is down the effective pixels-per-point is held where it was: the zoom
//! factor compensates for the new native scale, and positions egui-winit already converted at
//! the new scale are brought back. On release the app sets its own zoom again and the layout
//! adapts to the new monitor once, between gestures.

use eframe::egui::{self, Event, PointerButton, Pos2, RawInput};

#[derive(Default)]
pub struct Steady {
    /// Native scale and effective pixels-per-point seen last frame.
    native: Option<f32>,
    ppp: Option<f32>,
    /// A scale is being held for the gesture in progress.
    holding: bool,
    /// Buttons held, as seen by the events (released ones leave it).
    down: Vec<PointerButton>,
    last_pos: Option<Pos2>,
}

impl Steady {
    /// A gesture is in progress and the scale is being held for it.
    pub fn holding(&self) -> bool { self.holding }

    /// Adjust the input about to be processed. Call before the frame runs.
    pub fn hook(&mut self, ctx: &egui::Context, raw: &mut RawInput) {
        let native = raw.viewport().native_pixels_per_point.or(self.native).unwrap_or_else(|| ctx.native_pixels_per_point().unwrap_or(1.0));
        if !native.is_finite() || native <= 0.0 { return }
        let zoom = ctx.zoom_factor();
        let gathered = native * zoom;
        let down = !self.down.is_empty() || ctx.input(|i| i.pointer.any_down());
        if let (Some(old), Some(ppp)) = (self.native, self.ppp) {
            if (old - native).abs() > 1e-4 && down && ppp.is_finite() && ppp > 0.0 {
                // Hold the old pixels-per-point for the rest of the gesture. Set directly rather
                // than through `set_zoom_factor`, whose own correction of the screen rect assumes
                // the native scale did not change.
                ctx.options_mut(|o| o.zoom_factor = ppp / native);
                let k = gathered / ppp;
                // The screen and the positions egui-winit converted at the new scale, brought
                // back to the held one.
                if (k - 1.0).abs() > 1e-4 {
                    if let Some(r) = &mut raw.screen_rect { *r = egui::Rect::from_min_max((r.min.to_vec2() * k).to_pos2(), (r.max.to_vec2() * k).to_pos2()) }
                    for e in &mut raw.events { scale(e, k) }
                }
                self.holding = true;
            }
        }
        // Released (or focus lost with something held): nothing more to hold.
        self.track(ctx, raw);
        self.native = Some(native);
        let zoom_now = if self.holding { self.ppp.map_or(zoom, |p| p / native) } else { zoom };
        self.ppp = Some(native * zoom_now);
        // The events of this frame say what is held now (egui's own state is a frame behind).
        if self.down.is_empty() { self.holding = false }
    }

    /// Follow the buttons through the events, and release what a lost focus would leave stuck:
    /// the release then happens elsewhere and never reaches the window.
    fn track(&mut self, ctx: &egui::Context, raw: &mut RawInput) {
        let mut lost = false;
        for e in &raw.events {
            match e {
                Event::PointerMoved(p) => self.last_pos = Some(*p),
                Event::PointerButton { pos, button, pressed, .. } => {
                    self.last_pos = Some(*pos);
                    self.down.retain(|b| b != button);
                    if *pressed { self.down.push(*button) }
                }
                Event::WindowFocused(false) => lost = true,
                _ => {}
            }
        }
        if !lost { return }
        let held: Vec<PointerButton> = [PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle]
            .into_iter()
            .filter(|b| self.down.contains(b) || ctx.input(|i| i.pointer.button_down(*b)))
            .collect();
        let pos = self.last_pos.or_else(|| ctx.input(|i| i.pointer.latest_pos())).unwrap_or(Pos2::ZERO);
        for button in held { raw.events.push(Event::PointerButton { pos, button, pressed: false, modifiers: raw.modifiers }) }
        self.down.clear();
    }
}

/// Moving the window to a monitor of another scale: winit keeps the window's size in points, so
/// it grows or shrinks the moment most of it is on the other monitor. Grown, most of it is back
/// on the first one, which shrinks it again, and so on many times a second while it is dragged.
/// So while the window is being moved, the scale change waits; it is told once, when the window
/// is let go, and the window then takes its size on the monitor it was dropped on.
/// The largest the window may be, in pixels: what the screens can show (with room for borders
/// hanging off a maximised window), and never past the 8192 pixels the graphics card draws to.
/// A move between monitors of different scales once grew the window past that, and the card then
/// refused to draw it.
pub fn fit_window(w: i32, h: i32, screens: (i32, i32)) -> (i32, i32) {
    let most = |s: i32| if s > 0 { (s + 64).min(8192) } else { 8192 };
    (w.min(most(screens.0)), h.min(most(screens.1)))
}
#[derive(Default, Debug)]
pub struct Moves { moving: bool, known: u32 }
impl Moves {
    pub fn new(dpi: u32) -> Self { Moves { moving: false, known: dpi } }
    pub fn enter(&mut self) { self.moving = true }
    /// A scale change arrives: true to pass it on now.
    pub fn changed(&mut self, dpi: u32) -> bool {
        if self.moving { return false }
        self.known = dpi;
        true
    }
    /// The window is let go, on a monitor at `now`: the scale to tell, if it differs.
    pub fn exit(&mut self, now: u32) -> Option<u32> {
        self.moving = false;
        (now != self.known && now > 0).then(|| { self.known = now; now })
    }
}

/// Put `Moves` in front of the window's messages. Once per window.
pub fn calm_moves(frame: &eframe::Frame) {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
        use windows_sys::Win32::UI::Shell::SetWindowSubclass;
        let Ok(h) = frame.window_handle() else { return };
        let RawWindowHandle::Win32(w) = h.as_raw() else { return };
        let hwnd = w.hwnd.get() as windows_sys::Win32::Foundation::HWND;
        // SAFETY: the state lives as long as the window (it is never freed: one per run).
        unsafe {
            let state = Box::into_raw(Box::new(Moves::new(GetDpiForWindow(hwnd))));
            if SetWindowSubclass(hwnd, Some(win::calm), 0x416e_696d, state as usize) == 0 { drop(Box::from_raw(state)) } else { crate::win_pad::start(hwnd) }
        }
    }
    #[cfg(not(windows))]
    let _ = frame;
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::Shell::DefSubclassProc;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, GetWindowRect, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SWP_NOSIZE, WINDOWPOS, WM_DPICHANGED, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE, WM_INPUT, WM_MOUSEWHEEL, WM_POINTERDOWN, WM_POINTERUPDATE, WM_WINDOWPOSCHANGING};
    pub unsafe extern "system" fn calm(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, data: usize) -> LRESULT {
        let m = &mut *(data as *mut super::Moves);
        match msg {
            // The tilt of the pen, on its way to winit.
            WM_POINTERDOWN | WM_POINTERUPDATE => crate::tablet::message(wp),
            WM_MOUSEWHEEL => if crate::trackpad::wheel(wp) { return 0 },
            // Passed on: the system frees it.
            WM_INPUT => crate::win_pad::message(lp),
            WM_ENTERSIZEMOVE => m.enter(),
            WM_WINDOWPOSCHANGING if lp != 0 => {
                let p = &mut *(lp as *mut WINDOWPOS);
                if p.flags & SWP_NOSIZE == 0 {
                    (p.cx, p.cy) = super::fit_window(p.cx, p.cy, (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)));
                }
            }
            WM_DPICHANGED => if !m.changed((wp & 0xffff) as u32) { return 0 },
            WM_EXITSIZEMOVE => {
                // winit first learns the move is over, then the scale where it ended, with the
                // window where it is as the suggested place.
                let r = DefSubclassProc(hwnd, msg, wp, lp);
                if let Some(d) = m.exit(GetDpiForWindow(hwnd)) {
                    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                    if GetWindowRect(hwnd, &mut rect) != 0 {
                        DefSubclassProc(hwnd, WM_DPICHANGED, (d | d << 16) as usize, &rect as *const RECT as isize);
                    }
                }
                return r;
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

fn scale(e: &mut Event, k: f32) {
    let s = |p: &mut Pos2| *p = (p.to_vec2() * k).to_pos2();
    match e {
        Event::PointerMoved(p) => s(p),
        Event::PointerButton { pos, .. } => s(pos),
        Event::Touch { pos, .. } => s(pos),
        Event::Zoom(_) | Event::MouseWheel { .. } => {}
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{vec2, Rect, ViewportId, ViewportInfo};

    #[test]
    fn the_window_never_grows_past_the_screens_or_the_card() {
        // Two 4K screens side by side: the window that crashed, 10143 × 6035, is brought back.
        assert_eq!(fit_window(10143, 6035, (7680, 2160)), (7744, 2224));
        assert_eq!(fit_window(1600, 950, (7680, 2160)), (1600, 950), "a normal window untouched");
        assert_eq!(fit_window(3856, 2128, (3840, 2160)), (3856, 2128), "maximised, borders hanging off");
        assert_eq!(fit_window(20000, 20000, (30000, 30000)), (8192, 8192), "never past what the card draws");
        assert_eq!(fit_window(20000, 900, (0, 0)), (8192, 900));
    }
    fn input(native: f32, size: egui::Vec2, events: Vec<Event>) -> RawInput {
        let mut raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), events, ..Default::default() };
        raw.viewports.insert(ViewportId::ROOT, ViewportInfo { native_pixels_per_point: Some(native), ..Default::default() });
        raw
    }

    #[test]
    fn a_drag_keeps_its_scale_across_monitors_and_adapts_after() {
        let ctx = egui::Context::default();
        let mut s = Steady::default();
        // The window shows 1000x600 physical pixels: 1000x600 points at 100%.
        let frame = |s: &mut Steady, native: f32, events: Vec<Event>| {
            let phys = vec2(1000.0, 600.0);
            let mut raw = input(native, phys / (native * ctx.zoom_factor()), events);
            s.hook(&ctx, &mut raw);
            let mut seen = (None, Rect::NOTHING, 0.0, vec2(0.0, 0.0), false);
            let _ = ctx.run(raw, |c| {
                let (pos, delta, down) = c.input(|i| (i.pointer.latest_pos(), i.pointer.delta(), i.pointer.primary_down()));
                seen = (pos, c.screen_rect(), c.pixels_per_point(), delta, down);
            });
            seen
        };
        frame(&mut s, 1.0, vec![]);
        let p = egui::pos2(400.0, 300.0);
        frame(&mut s, 1.0, vec![Event::PointerMoved(p)]);
        frame(&mut s, 1.0, vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Default::default() }]);
        let (_, r0, ppp0, ..) = frame(&mut s, 1.0, vec![Event::PointerMoved(p + vec2(10.0, 0.0))]);
        // The window lands on a 150% monitor. egui-winit converts the cursor (physical 420, 300)
        // at the new scale: 280, 200 points.
        let (pos, r1, ppp1, delta, down) = frame(&mut s, 1.5, vec![Event::PointerMoved(egui::pos2(420.0, 300.0) / 1.5)]);
        assert!(down && s.holding());
        assert!((ppp1 - ppp0).abs() < 1e-4, "same scale mid-drag: {ppp0} {ppp1}");
        assert!((r1.width() - r0.width()).abs() < 0.5, "same layout mid-drag: {r0:?} {r1:?}");
        let pos = pos.unwrap();
        assert!((pos.x - 420.0).abs() < 0.5 && (pos.y - 300.0).abs() < 0.5, "no jump: {pos:?}");
        assert!(delta.length() < 11.0, "a step of 10 points, not a jump: {delta:?}");
        // Later moves are converted with the held scale by egui-winit itself.
        let (pos, _, ppp2, delta, _) = frame(&mut s, 1.5, vec![Event::PointerMoved(egui::pos2(430.0, 300.0))]);
        assert!((ppp2 - ppp0).abs() < 1e-4 && (pos.unwrap().x - 430.0).abs() < 0.5 && delta.length() < 11.0);
        // Released: holding stops, and the app's own zoom takes over again.
        frame(&mut s, 1.5, vec![Event::PointerButton { pos: egui::pos2(430.0, 300.0), button: PointerButton::Primary, pressed: false, modifiers: Default::default() }]);
        assert!(!s.holding());
        ctx.set_zoom_factor(1.0);
        let (_, r3, ppp3, ..) = frame(&mut s, 1.5, vec![]);
        assert!((ppp3 - 1.5).abs() < 1e-4 && (r3.width() - 1000.0 / 1.5).abs() < 0.5, "{ppp3} {r3:?}");
        // A scale change with nothing held reflows at once.
        let (_, _, ppp4, ..) = frame(&mut s, 1.25, vec![]);
        assert!((ppp4 - 1.25).abs() < 1e-4);
    }

    #[test]
    fn a_window_moved_across_monitors_changes_scale_once_when_dropped() {
        let mut m = Moves::new(96);
        m.enter();
        // Dragged back and forth over the border: nothing passes, nothing resizes.
        for d in [144, 96, 144, 96, 144] { assert!(!m.changed(d)) }
        assert_eq!(m.exit(144), Some(144), "dropped on the 150 % monitor: told once");
        m.enter();
        assert!(!m.changed(96));
        assert!(!m.changed(144));
        assert_eq!(m.exit(144), None, "back where it started: nothing to tell");
        // Not dragged (a keyboard move, a settings change): passed on at once.
        assert!(m.changed(120));
        assert_eq!(m.exit(120), None);
    }
    #[test]
    fn losing_focus_mid_drag_releases_the_button() {
        let ctx = egui::Context::default();
        let mut s = Steady::default();
        let p = egui::pos2(50.0, 50.0);
        let run = |s: &mut Steady, events: Vec<Event>| {
            let mut raw = input(1.0, vec2(400.0, 300.0), events);
            s.hook(&ctx, &mut raw);
            let mut down = false;
            let _ = ctx.run(raw, |c| down = c.input(|i| i.pointer.any_down()));
            down
        };
        run(&mut s, vec![Event::PointerMoved(p)]);
        assert!(run(&mut s, vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Default::default() }]));
        assert!(!run(&mut s, vec![Event::WindowFocused(false)]), "no stuck drag");
    }
}

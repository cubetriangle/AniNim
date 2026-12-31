//! A trackpad: two fingers move what is under the pointer, a pinch zooms, and turning them turns the
//! canvas, as on a touch screen (`touch::Nav`). A mouse wheel is left as it is.
//!
//! What is told differs. A Mac tells all of it, the turn only to `mac_window`. Windows makes a wheel
//! of the fingers, by parts of a notch, and never tells a turn: where each finger is gets read from
//! the trackpad itself (`win_pad`, `Fingers`). Linux tells the pinch and the turn apart from winit
//! (`linux_pad`). With an old trackpad that tells none of it, Alt with two fingers turns.
use crate::touch::Nav;
use eframe::egui::{Event, MouseWheelUnit, Pos2, RawInput, Vec2};

/// Zoom of a pinch told as a wheel, or of Ctrl with two fingers: by notch, and by point.
const NOTCH: f32 = 0.3;
const POINT: f32 = 0.005;
/// Radians by point, Alt held.
const LEAN: f32 = 0.006;
/// The canvas turns once the fingers have turned by this: a pinch alone keeps it straight.
const TURN: f32 = 0.09;
/// Whole notches this soon after parts of one are the trackpad's too, in seconds.
const SOON: f64 = 0.4;

#[derive(Default)]
pub struct Pad { nav: Option<Nav>, /** When it last scrolled. */ last: Option<f64>, /** When the fingers last pinched or turned. */ held: Option<f64>, /** How far the fingers have turned, and when. */ lean: (f32, f64) }

/// What the system told apart from the window's events since the last frame: the zoom, and the turn
/// in radians, clockwise. `sure`: the turn is meant, however small. `held`: the fingers pinch or
/// turn, so `shift` is how they move, and the wheel made of them says nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Told { pub zoom: f32, pub turn: f32, pub shift: Vec2, pub sure: bool, pub held: bool }
impl Default for Told { fn default() -> Self { Told { zoom: 1.0, turn: 0.0, shift: Vec2::ZERO, sure: false, held: false } } }
impl Told {
    pub fn add(&mut self, o: Told) {
        self.zoom *= o.zoom;
        self.turn += o.turn;
        self.shift += o.shift;
        (self.sure, self.held) = (o.sure, self.held || o.held);
    }
}

/// Two fingers of a trackpad, from where each of them is. A slide is left to the system, which
/// knows its direction and its glide; once they pinch or turn, all they do counts, to the lift.
#[cfg(any(windows, test))]
#[derive(Default)]
pub struct Fingers { on: Option<Two> }
#[cfg(any(windows, test))]
struct Two { ids: [u32; 2], start: (Pos2, Vec2), last: (Pos2, Vec2), /** Since the start. */ angle: f32, held: bool, turns: bool, zooms: bool }
#[cfg(any(windows, test))]
impl Fingers {
    /// A pinch or a turn begins when each finger has gone round or apart by this part of the space
    /// between them, and more so than both have slid.
    const PART: f32 = 0.05;
    /// Every finger that touches now: which one, and where.
    pub fn frame(&mut self, touching: &[(u32, Pos2)]) -> Option<Told> {
        let [a, b] = touching else { self.on = None; return None };
        let (a, b) = if a.0 <= b.0 { (a, b) } else { (b, a) };
        let now = (a.1 + (b.1 - a.1) * 0.5, b.1 - a.1);
        if now.1.length() < 1.0 { return None }
        let Some(t) = self.on.as_mut().filter(|t| t.ids == [a.0, b.0]) else {
            self.on = Some(Two { ids: [a.0, b.0], start: now, last: now, angle: 0.0, held: false, turns: false, zooms: false });
            return None;
        };
        let (was, before) = (std::mem::replace(&mut t.last, now), t.held);
        let step = (was.1.x * now.1.y - was.1.y * now.1.x).atan2(was.1.dot(now.1));
        t.angle += step;
        let (wide, grown) = (t.start.1.length(), now.1.length() / t.start.1.length());
        let (round, apart) = (t.angle.abs() * 0.5, (grown - 1.0).abs() * 0.5);
        if !t.held {
            let slid = (now.0 - t.start.0).length() / wide;
            t.held = round.max(apart) > Self::PART.max(slid * 0.6);
        }
        if !t.held { return None }
        t.turns |= t.angle.abs() > TURN;
        t.zooms |= (grown - 1.0).abs() > 0.08;
        Some(Told {
            zoom: if t.zooms { now.1.length() / was.1.length() } else { 1.0 }, turn: if t.turns { step } else { 0.0 },
            shift: if before { now.0 - was.0 } else { Vec2::ZERO }, sure: true, held: true,
        })
    }
}

/// What came from the window's messages or another thread, until the next frame.
#[cfg(any(windows, target_os = "linux"))]
pub mod bin {
    use super::Told;
    use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, Mutex, OnceLock};
    static TOLD: Mutex<Option<Told>> = Mutex::new(None);
    static CTX: OnceLock<eframe::egui::Context> = OnceLock::new();
    /// The preference; without it, nothing is kept.
    static ON: AtomicBool = AtomicBool::new(true);
    pub fn start(ctx: &eframe::egui::Context) { let _ = CTX.set(ctx.clone()); }
    pub fn on() -> bool { ON.load(Relaxed) }
    pub fn turn_on(on: bool) { ON.store(on, Relaxed) }
    pub fn scale() -> f32 { CTX.get().map_or(1.0, |c| c.pixels_per_point()) }
    pub fn put(t: Told) {
        if !on() { return }
        TOLD.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Told::default).add(t);
        if let Some(c) = CTX.get() { c.request_repaint() }
    }
    pub fn take() -> Told { TOLD.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default() }
}

impl Pad {
    /// How the trackpad moved the view in this frame.
    pub fn nav(&self) -> Option<Nav> { self.nav }
    /// `at`: the pointer. `line`: points in a notch. `speed`: of the zoom.
    pub fn hook(&mut self, raw: &mut RawInput, at: Option<Pos2>, line: f32, speed: f32, told: Told) {
        let now = raw.time.unwrap_or(0.0);
        let (mut shift, mut zoom, mut turn) = (told.shift, told.zoom, 0.0);
        if told.held { self.held = Some(now) }
        let held = self.held.is_some_and(|t| now - t < 0.1);
        raw.events.retain(|e| match e {
            Event::Zoom(f) => { zoom *= f; false }
            Event::MouseWheel { unit, delta, modifiers } => {
                let part = |v: f32| (v - v.round()).abs() > 1e-3;
                let pad = match unit {
                    MouseWheelUnit::Point => true,
                    // The wheel of a mouse is accelerated on a Mac: parts of a notch say nothing there.
                    MouseWheelUnit::Line => !cfg!(target_os = "macos") && (part(delta.x) || part(delta.y) || held || self.last.is_some_and(|t| now - t < SOON)),
                    MouseWheelUnit::Page => false,
                };
                if !pad { return true }
                self.last = Some(now);
                if held { return false }
                let (d, by) = if *unit == MouseWheelUnit::Point { (*delta, POINT) } else { (*delta * line, NOTCH / line) };
                if modifiers.command || modifiers.ctrl { zoom *= (d.y * by).exp() }
                else if modifiers.alt { turn += (d.x + d.y) * LEAN }
                else { shift += d }
                false
            }
            _ => true,
        });
        if told.sure { turn += told.turn } else if told.turn != 0.0 {
            if now - self.lean.1 > SOON { self.lean.0 = 0.0 }
            self.lean.1 = now;
            // Free once past it, whichever way they turn after.
            if self.lean.0.abs() >= TURN { turn += told.turn } else { self.lean.0 += told.turn }
        }
        let zoom = if zoom.is_finite() && zoom > 0.0 { zoom.powf(speed) } else { 1.0 };
        self.nav = at.filter(|_| shift != Vec2::ZERO || zoom != 1.0 || turn != 0.0).map(|middle| Nav { middle, shift, zoom, turn, fit: false });
    }
}

/// Windows: a pinch comes as a wheel with Ctrl, though the key is up. winit drops that mark.
#[cfg(windows)]
pub fn wheel(wparam: usize) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL};
    const MK_CONTROL: usize = 8;
    // SAFETY: only reads the state of a key.
    if !bin::on() || wparam & MK_CONTROL == 0 || unsafe { GetKeyState(VK_CONTROL as i32) } < 0 { return false }
    // Read from the fingers already, more finely.
    if !crate::win_pad::reads() { bin::put(Told { zoom: ((wparam >> 16) as u16 as i16 as f32 / 120.0 * NOTCH).exp(), ..Told::default() }) }
    true
}
/// What the system tells apart.
pub fn told() -> Told {
    #[cfg(any(windows, target_os = "linux"))]
    { bin::take() }
    #[cfg(target_os = "macos")]
    { Told { turn: crate::mac_window::turned(), ..Told::default() } }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    { Told::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, vec2, Modifiers};
    fn wheel(unit: MouseWheelUnit, x: f32, y: f32, modifiers: Modifiers) -> Event { Event::MouseWheel { unit, delta: vec2(x, y), modifiers } }
    fn run(p: &mut Pad, time: f64, events: Vec<Event>, told: Told) -> (Option<Nav>, usize) {
        let mut raw = RawInput { time: Some(time), events, ..Default::default() };
        p.hook(&mut raw, Some(pos2(50.0, 60.0)), 40.0, 1.0, told);
        (p.nav(), raw.events.len())
    }
    use MouseWheelUnit::{Line, Point};
    const NO: Modifiers = Modifiers::NONE;
    #[test]
    fn two_fingers_move_and_a_pinch_zooms() {
        let mut p = Pad::default();
        let (n, left) = run(&mut p, 1.0, vec![wheel(Point, 5.0, -7.0, NO), wheel(Point, 1.0, 0.0, NO)], Told::default());
        let n = n.unwrap();
        assert_eq!((n.shift, n.zoom, n.turn, n.middle, left), (vec2(6.0, -7.0), 1.0, 0.0, pos2(50.0, 60.0), 0));
        let n = run(&mut p, 1.1, vec![Event::Zoom(1.5)], Told::default()).0.unwrap();
        assert_eq!((n.shift, n.zoom), (Vec2::ZERO, 1.5));
        assert!(run(&mut p, 1.2, vec![], Told::default()).0.is_none());
        assert!(run(&mut p, 1.3, vec![wheel(Point, 0.0, 20.0, Modifiers::COMMAND)], Told::default()).0.unwrap().zoom > 1.05);
        assert!(run(&mut p, 1.4, vec![wheel(Point, 20.0, 0.0, Modifiers::ALT)], Told::default()).0.unwrap().turn > 0.1);
    }
    #[test]
    fn a_mouse_wheel_is_left_alone() {
        let mut p = Pad::default();
        let (n, left) = run(&mut p, 1.0, vec![wheel(Line, 0.0, 1.0, NO), wheel(Line, 0.0, -2.0, NO)], Told::default());
        assert!(n.is_none() && left == 2);
        if cfg!(target_os = "macos") { return }
        // Parts of a notch: a trackpad, and so is a whole one right after.
        assert_eq!(run(&mut p, 2.0, vec![wheel(Line, 0.0, 0.25, NO)], Told::default()).0.unwrap().shift, vec2(0.0, 10.0));
        assert_eq!(run(&mut p, 2.1, vec![wheel(Line, 0.0, 1.0, NO)], Told::default()).0.unwrap().shift, vec2(0.0, 40.0));
        assert!(run(&mut p, 3.0, vec![wheel(Line, 0.0, 1.0, NO)], Told::default()).0.is_none());
    }
    #[test]
    fn the_canvas_turns_past_a_first_step() {
        let mut p = Pad::default();
        let turn = |p: &mut Pad, t: f64| run(p, t, vec![], Told { turn: 0.05, ..Told::default() }).0.map_or(0.0, |n| n.turn);
        assert_eq!([1.0, 1.1, 1.2, 1.3].map(|t| turn(&mut p, t)), [0.0, 0.0, 0.05, 0.05]);
        assert_eq!(turn(&mut p, 5.0), 0.0, "another gesture");
    }
    /// Two fingers from where they are: `go` gives the middle, the angle and the space between them at 0..1.
    fn fingers(go: impl Fn(f32) -> (Pos2, f32, f32)) -> Told {
        let (mut f, mut all) = (Fingers::default(), Told::default());
        for i in 0..=40 {
            let (c, a, d) = go(i as f32 / 40.0);
            let half = vec2(a.cos(), a.sin()) * d * 0.5;
            if let Some(t) = f.frame(&[(7, c + half), (3, c - half)]) { all.add(t) }
        }
        all
    }
    #[test]
    fn a_turn_and_a_pinch_are_read_from_the_fingers() {
        let c = pos2(400.0, 300.0);
        let t = fingers(|k| (c, 3.0 + k, 200.0));
        assert!(t.turn > 0.85 && t.turn <= 1.0 && (t.zoom - 1.0).abs() < 1e-3 && t.held, "{t:?}, also past half a turn");
        let t = fingers(|k| (c, 0.4, 200.0 + 200.0 * k));
        assert!(t.zoom > 1.8 && t.zoom <= 2.0 && t.turn == 0.0, "{t:?}");
        let t = fingers(|k| (c + vec2(60.0, 0.0) * k, -k, 200.0 - 80.0 * k));
        assert!(t.turn < -0.8 && t.zoom < 0.7 && t.shift.x > 40.0, "{t:?}, all at once");
        // A slide, the hand bending a little: the system's own.
        assert_eq!(fingers(|k| (c + vec2(0.0, 300.0) * k, 0.12 * k, 200.0 + 10.0 * k)), Told::default());
        let mut f = Fingers::default();
        for x in [0.0, 50.0] { assert!(f.frame(&[(1, c), (2, pos2(x, 0.0)), (3, pos2(9.0, x))]).is_none(), "three fingers") }
    }
    #[test]
    fn the_wheel_made_of_a_pinch_says_nothing() {
        let mut p = Pad::default();
        let told = Told { turn: 0.02, sure: true, held: true, shift: vec2(3.0, 0.0), ..Told::default() };
        let (n, left) = run(&mut p, 1.0, vec![wheel(Point, 0.0, 16.0, NO)], told);
        assert_eq!((n.unwrap().turn, n.unwrap().shift, left), (0.02, vec2(3.0, 0.0), 0));
        assert!(run(&mut p, 1.02, vec![wheel(Point, 0.0, 16.0, NO)], Told::default()).0.is_none());
        assert!(run(&mut p, 1.5, vec![wheel(Point, 0.0, 16.0, NO)], Told::default()).0.is_some());
    }
}

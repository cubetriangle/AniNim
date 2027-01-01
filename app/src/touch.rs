//! Fingers on a touch screen. The window gives one pointer that follows the first touch; here the
//! pointer is made again from the touches, so that several fingers never draw: they move, zoom and
//! turn what is under them, a quick pinch shows the whole of it again, a tap of two undoes and a
//! tap of three redoes. A pen draws at once, whatever
//! else (a palm) rests on the screen; with no finger down, all it does goes through untouched.
use eframe::egui::{self, Event, Pos2, TouchId, TouchPhase, Vec2};
use std::collections::VecDeque;

/// Whether a touch is a pen. Windows says so in its messages (one it said nothing about is taken
/// for a pen: nothing changes for it). Elsewhere a finger has no force: a browser gives it 0,
/// Linux gives none.
#[cfg(not(windows))]
fn is_pen(_: TouchId, force: Option<f32>) -> bool { force.is_some_and(|f| f > 0.0) }
#[cfg(windows)]
fn is_pen(id: TouchId, _: Option<f32>) -> bool { !crate::tablet::is_finger(id.0) }

/// A lone finger waits this long, in seconds, for others to land.
const WAIT: f64 = 0.12;
/// A stroke of a finger younger than this is let go when a second one lands.
const LATE: f64 = 0.35;
/// Longest tap of several fingers, and how far they may slide.
const TAP: f64 = 0.5;
const SLIDE: f32 = 14.0;
/// A lone touch that has not left its place since it landed, for this long, is a right click.
/// Once it has moved, never: a slow stroke, or a pause in one, goes on.
/// Only in a browser, where there is no other right click, and on a Mac, whose apps all do it.
pub const LONG: f64 = 0.7;
const PLACE: f32 = 4.0;
/// Two fingers that come together in less than this, by so much of what was between them and by so
/// many points, and lift: the whole view again. Slower, they only zoom out.
const QUICK: f64 = 0.35;
const CLOSER: f32 = 0.6;
const CLOSE: f32 = 90.0;
/// They lift while still coming together, by this many points a second over the last moment: a
/// zoom ends with the fingers at rest.
const FLING: f32 = 350.0;
const MOMENT: f64 = 0.08;
/// On a list, a finger is waited for longer, and scrolls once it has gone this far along it. Held
/// still, it takes what is under it; across the list, too (a slider).
const HOLD: f64 = 0.35;
const ALONG: f32 = 7.0;
/// Let go, the list glides on: its speed is divided by e in this long, down to a crawl.
const EASE: f32 = 0.33;
const CRAWL: f32 = 18.0;
/// The canvas turns once two fingers have turned by this, in radians: a pinch alone keeps it straight.
const TURN: f32 = 0.09;

#[derive(Clone, Copy, PartialEq)]
enum Mode { Idle, /** One finger, held back. */ Wait, /** This touch is the pointer. */ Draw { id: TouchId, pen: bool }, /** Several fingers. */ Many, /** This finger scrolls a list. */ Scroll(TouchId) }

struct Finger { id: TouchId, from: Pos2, at: Pos2, /** Where it was at the last frame. */ seen: Pos2, /** egui knows of it. */ told: bool }

/// How the fingers moved the canvas since the last frame, about their middle.
#[derive(Clone, Copy, Debug)]
pub struct Nav { pub middle: Pos2, pub shift: Vec2, pub zoom: f32, /** In radians. */ pub turn: f32, /** A quick pinch: the whole view again, nothing else. */ pub fit: bool }

/// What the fingers asked for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Said { Undo, Redo, /** The stroke begun was the first finger of several. */ LetGo }

/// What a frame gets: the events after a word.
type Step = (Option<Said>, Vec<Event>);

pub struct Touches {
    mode: Mode, /** The fingers on the screen. */ down: Vec<Finger>, held: Vec<Event>, since: f64, /** Between two fingers, as the last landed. */ spread: f32, /** The same, lately. */ apart: VecDeque<(f64, f32)>, most: usize, slid: bool, left: bool,
    /// Frames to come: a stroke must be seen begun before it can be let go.
    steps: VecDeque<Step>,
    said: Option<Said>,
    nav: Option<Nav>, /** How far the fingers have turned, and the most. */ lean: f32, turned: f32,
    /// The mouse, or a pen that goes through untouched, is down.
    pressed: bool,
    /// The touches that have pressed.
    pens: Vec<TouchId>,
    /// The finger landed on a list, which goes sideways or not.
    list: Option<bool>,
    /// How far lists scroll in this frame, and the last ways of the finger, with when.
    scroll: Vec2, ways: VecDeque<(f64, Vec2)>,
    /// A list glides at this speed, last moved then.
    glide: Option<(Vec2, f64)>,
    /// The finger only stopped a list: its tap is not a click.
    stops: bool,
    /// A long press is a right click.
    long: bool,
    /// The window tells every touch a second time, as the mouse, a pen's too: a browser.
    twice: bool,
}
impl Default for Touches {
    fn default() -> Self {
        Touches { mode: Mode::Idle, down: vec![], held: vec![], since: 0.0, spread: 0.0, apart: VecDeque::new(), most: 0, slid: false, left: false, steps: VecDeque::new(), said: None, nav: None, lean: 0.0, turned: 0.0, pressed: false, pens: vec![], list: None, scroll: Vec2::ZERO, ways: VecDeque::new(), glide: None, stops: false, long: cfg!(any(target_arch = "wasm32", target_os = "macos")), twice: cfg!(target_arch = "wasm32") }
    }
}

impl Touches {
    /// Something is to be decided in so many seconds.
    pub fn wait(&self, now: f64) -> Option<f64> {
        if !self.steps.is_empty() { return Some(0.0) }
        match self.mode {
            _ if self.glide.is_some() => Some(0.0),
            Mode::Wait => Some((self.since + self.patience() - now).max(0.0)),
            Mode::Draw { .. } if self.long && !self.left => Some((self.since + LONG - now).max(0.0)),
            _ => None,
        }
    }
    /// What the fingers asked for, to be done before the events of this frame.
    pub fn said(&mut self) -> Option<Said> { self.said.take() }
    /// How they moved the canvas in this frame.
    pub fn nav(&self) -> Option<Nav> { self.nav }
    /// How far a finger scrolls the list it is on in this frame.
    pub fn scroll(&self) -> Vec2 { self.scroll }
    fn patience(&self) -> f64 { if self.list.is_some() { HOLD } else { WAIT } }
    /// Several fingers are, or were just, on the screen.
    pub fn several(&self) -> bool { self.mode == Mode::Many }

    /// `later`: events given before still wait for a frame of their own. `list`: whether there is
    /// a list at a point, that goes sideways or not.
    pub fn hook(&mut self, raw: &mut egui::RawInput, later: bool, list: impl Fn(Pos2) -> Option<bool>) {
        let now = raw.time.unwrap_or(0.0);
        let mods = raw.modifiers;
        self.nav = None;
        self.scroll = Vec2::ZERO;
        if raw.events.iter().any(|e| matches!(e, Event::Touch { phase: TouchPhase::Start, .. })) { self.stops = self.glide.is_some() }
        if let Some((speed, last)) = &mut self.glide {
            let dt = (now - *last).clamp(0.0, 0.05) as f32;
            self.scroll = *speed * dt;
            *last = now;
            *speed *= (-dt / EASE).exp();
            // Anything else that is done stops it.
            let over = speed.length() < CRAWL || raw.events.iter().any(|e| matches!(e, Event::PointerMoved(_) | Event::PointerButton { .. } | Event::Touch { .. } | Event::MouseWheel { .. }));
            if over { self.glide = None; if raw.events.is_empty() { raw.events.push(Event::PointerGone) } }
        }
        // Lifted, a pen has no force either: it is known by its presses.
        for e in &raw.events { if let Event::Touch { id, force, .. } = e { if is_pen(*id, *force) && !self.pens.contains(id) { self.pens.push(*id) } } }
        let pens = std::mem::take(&mut self.pens);
        let finger = |e: &Event| matches!(e, Event::Touch { id, .. } if !pens.contains(id));
        self.pens = pens.iter().copied().filter(|p| !raw.events.iter().any(|e| matches!(e, Event::Touch { id, phase: TouchPhase::End | TouchPhase::Cancel, .. } if id == p))).collect();
        if self.mode == Mode::Idle && self.steps.is_empty() && !self.twice {
            if self.pressed || !raw.events.iter().any(finger) {
                // The mouse or a pen at work. A palm beside it is left out, with the pointer the
                // window makes of it.
                let mut palm = None;
                raw.events.retain(|e| match e {
                    Event::Touch { pos, .. } if finger(e) => { palm = Some(*pos); false }
                    Event::Touch { .. } => { palm = None; true }
                    Event::PointerMoved(p) | Event::PointerButton { pos: p, button: egui::PointerButton::Primary, .. } if palm == Some(*p) => false,
                    Event::PointerGone if palm.is_some() => false,
                    Event::PointerButton { button: egui::PointerButton::Primary, pressed, .. } => { self.pressed = *pressed; true }
                    _ => true,
                });
                return;
            }
        }
        if self.mode == Mode::Idle && self.steps.is_empty() && !raw.events.iter().any(|e| matches!(e, Event::Touch { .. })) { return }
        let mut out: Vec<Event> = vec![];
        for e in std::mem::take(&mut raw.events) {
            match e {
                // Those of the first touch: made again below.
                Event::PointerMoved(_) | Event::PointerGone | Event::PointerButton { button: egui::PointerButton::Primary, .. } => {}
                Event::Touch { id, phase, pos, force, .. } => {
                    if phase == TouchPhase::Start && self.mode == Mode::Idle { self.list = list(pos) }
                    // On a list, a pen is one more finger.
                    let pen = is_pen(id, force) && !(self.list.is_some() && matches!(self.mode, Mode::Idle | Mode::Wait | Mode::Scroll(_)) && self.down.iter().all(|f| f.id == id));
                    self.touch(e, id, phase, pos, pen, now, mods, &mut out)
                }
                e => out.push(e),
            }
        }
        if self.mode == Mode::Wait && now - self.since >= self.patience() { self.draw(false, mods, &mut out) }
        if self.long && matches!(self.mode, Mode::Draw { .. }) && !self.left && now - self.since >= LONG {
            let at = self.down.iter().find(|f| matches!(self.mode, Mode::Draw { id, .. } if id == f.id)).map_or(Pos2::ZERO, |f| f.from);
            self.let_go(at, mods, &mut out);
            let right = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: mods };
            // The press and the release, a frame each.
            self.step(None, &mut out);
            out.push(right(true));
            self.step(None, &mut out);
            out.push(right(false));
            (self.mode, self.slid) = (Mode::Many, true);
        }
        self.moved();
        self.step(None, &mut out);
        self.steps.retain(|s| s.0.is_some() || !s.1.is_empty());
        if !later { if let Some((said, events)) = self.steps.pop_front() { (self.said, raw.events) = (said, events) } }
    }
    /// What comes next is for another frame, `out` being for this one; `said` goes before `out`.
    fn step(&mut self, said: Option<Said>, out: &mut Vec<Event>) { self.steps.push_back((said, std::mem::take(out))) }
    /// The stroke of the first finger is dropped, in a frame of its own.
    fn let_go(&mut self, at: Pos2, mods: egui::Modifiers, out: &mut Vec<Event>) {
        self.step(None, out);
        out.push(press(at, false, mods));
        self.step(Some(Said::LetGo), out);
    }
    /// Two fingers or more, once they slide: how the canvas follows them.
    fn moved(&mut self) {
        let n = self.down.len() as f32;
        if self.mode == Mode::Many && self.down.len() > 1 && self.slid {
            let middle = |at: fn(&Finger) -> Pos2| self.down.iter().fold(Vec2::ZERO, |s, f| s + at(f).to_vec2()) / n;
            let (a, b) = (middle(|f| f.seen), middle(|f| f.at));
            let (mut before, mut after, mut turn) = (0.0, 0.0, 0.0);
            for f in &self.down {
                let (u, v) = (f.seen.to_vec2() - a, f.at.to_vec2() - b);
                (before, after) = (before + u.length(), after + v.length());
                turn += (u.x * v.y - u.y * v.x).atan2(u.x * v.x + u.y * v.y) / n;
            }
            let zoom = if before > 1.0 && after > 1.0 { after / before } else { 1.0 };
            // Free once past it, whichever way they turn after.
            let free = self.turned >= TURN;
            if !free { self.lean += turn; self.turned = self.lean.abs() }
            self.nav = Some(Nav { middle: a.to_pos2(), shift: b - a, zoom, turn: if free { turn } else { 0.0 }, fit: false });
        }
        self.down.iter_mut().for_each(|f| f.seen = f.at);
    }

    /// The finger held back is the pointer after all: what it did comes through.
    fn draw(&mut self, pen: bool, mods: egui::Modifiers, out: &mut Vec<Event>) {
        for e in std::mem::take(&mut self.held) {
            let Event::Touch { id, phase, pos, .. } = &e else { continue };
            let start = *phase == TouchPhase::Start;
            if start { self.mode = Mode::Draw { id: *id, pen }; out.push(press(*pos, true, mods)) } else { out.push(Event::PointerMoved(*pos)) }
            out.push(e);
            // The press has a frame of its own: what is under the finger is what it landed on, not
            // what it has reached since.
            if start { self.step(None, out) }
        }
        self.down.iter_mut().for_each(|f| f.told = true);
    }
    /// The Pencil takes the pointer; the fingers are forgotten.
    fn pen(&mut self, e: Event, id: TouchId, pos: Pos2, mods: egui::Modifiers, out: &mut Vec<Event>) {
        if let Mode::Draw { pen: false, id: first } = self.mode { let at = self.down.iter().find(|f| f.id == first).map_or(pos, |f| f.at); self.let_go(at, mods, out) }
        for f in self.down.iter_mut().filter(|f| f.told) { f.told = false; out.push(over(&e, f.id, f.at)) }
        self.held.clear();
        (self.mode, self.left) = (Mode::Draw { id, pen: true }, true);
        if let Some(f) = self.down.iter_mut().find(|f| f.id == id) { f.told = true }
        out.push(press(pos, true, mods));
        out.push(match e { Event::Touch { device_id, id, pos, force, .. } => Event::Touch { device_id, id, phase: TouchPhase::Start, pos, force }, e => e });
    }

    #[allow(clippy::too_many_arguments)]
    fn touch(&mut self, e: Event, id: TouchId, phase: TouchPhase, pos: Pos2, presses: bool, now: f64, mods: egui::Modifiers, out: &mut Vec<Event>) {
        match phase {
            TouchPhase::Start => {
                self.down.retain(|f| f.id != id);
                self.down.push(Finger { id, from: pos, at: pos, seen: pos, told: false });
                match self.mode {
                    Mode::Idle => { (self.mode, self.since, self.most, self.slid, self.left) = (Mode::Wait, now, 1, false, false); (self.lean, self.turned) = (0.0, 0.0); self.held = vec![e]; if presses { self.draw(true, mods, out) } }
                    Mode::Draw { pen: true, .. } => {}
                    _ if presses => self.pen(e, id, pos, mods, out),
                    Mode::Wait => { out.append(&mut self.held); self.many(e, now, out) }
                    Mode::Draw { .. } if now - self.since < LATE => {
                        self.let_go(self.down[0].at, mods, out);
                        self.many(e, now, out);
                    }
                    Mode::Draw { .. } | Mode::Scroll(_) => {}
                    Mode::Many => self.many(e, now, out),
                }
            }
            TouchPhase::Move => {
                let Some(f) = self.down.iter_mut().find(|f| f.id == id) else { return };
                let (from, before) = (f.from, f.at);
                f.at = pos;
                let (slid, told, left) = (f.from.distance(pos) > SLIDE, f.told, f.from.distance(pos) > PLACE);
                if !matches!(self.mode, Mode::Draw { id: i, .. } if i != id) { self.left |= left }
                if let (Mode::Many, [a, b]) = (self.mode, &self.down[..]) {
                    self.apart.push_back((now, a.at.distance(b.at)));
                    while self.apart.len() > 1 && now - self.apart[0].0 > 2.0 * MOMENT { self.apart.pop_front(); }
                }
                match self.mode {
                    Mode::Wait => {
                        self.held.push(e);
                        let way = pos - from;
                        match self.list {
                            _ if presses => self.draw(true, mods, out),
                            Some(sideways) if way.length() > ALONG => if (way.x.abs() > way.y.abs()) == sideways {
                                self.held.clear();
                                self.mode = Mode::Scroll(id);
                                self.ways.clear();
                                // The pointer shows which list.
                                out.push(Event::PointerMoved(from));
                            } else { self.draw(false, mods, out) },
                            _ => {}
                        }
                    }
                    Mode::Scroll(i) if i == id => {
                        self.scroll += pos - before;
                        self.ways.push_back((now, pos - before));
                        while self.ways.len() > 1 && now - self.ways[0].0 > 0.09 { self.ways.pop_front(); }
                    }
                    Mode::Draw { id: i, .. } if i == id => { if presses { self.mode = Mode::Draw { id, pen: true } } out.push(Event::PointerMoved(pos)); out.push(e) }
                    Mode::Draw { pen: true, .. } => {}
                    _ if presses => self.pen(e, id, pos, mods, out),
                    Mode::Many => { self.slid |= slid; if told { out.push(e) } }
                    _ => {}
                }
            }
            TouchPhase::End | TouchPhase::Cancel => {
                if let (Mode::Many, 2, TouchPhase::End, [a, b]) = (self.mode, self.most, phase, &self.down[..]) {
                    let now_apart = a.at.distance(b.at);
                    let before = self.apart.iter().find(|a| now - a.0 <= MOMENT).map_or(now_apart, |a| a.1);
                    let flung = (before - now_apart) / MOMENT as f32 > FLING;
                    if flung && now - self.since < QUICK && now_apart < self.spread * CLOSER && self.spread - now_apart > CLOSE {
                        self.nav = Some(Nav { middle: a.at + (b.at - a.at) / 2.0, shift: Vec2::ZERO, zoom: 1.0, turn: 0.0, fit: true });
                        // Should both lift at once, the pointer stays on the panel for this frame.
                        out.push(Event::PointerMoved(a.at + (b.at - a.at) / 2.0));
                        self.step(None, out);
                    }
                }
                let told = self.down.iter().any(|f| f.id == id && f.told);
                self.down.retain(|f| f.id != id);
                if self.mode == Mode::Wait { if phase == TouchPhase::End && !self.stops { self.draw(false, mods, out) } else { self.held.clear(); self.mode = Mode::Idle } }
                match self.mode {
                    Mode::Draw { id: i, .. } if i == id => {
                        out.extend([press(pos, false, mods), Event::PointerGone, e]);
                        // A palm still there says nothing more.
                        (self.mode, self.slid) = (Mode::Many, true);
                    }
                    Mode::Scroll(i) if i == id => {
                        let way = self.ways.iter().filter(|w| now - w.0 < 0.09).fold(Vec2::ZERO, |s, w| s + w.1);
                        let speed = way / 0.09;
                        if speed.length() > 80.0 { self.glide = Some((speed, now)) } else { out.push(Event::PointerGone) }
                        self.mode = if self.down.is_empty() { Mode::Idle } else { (self.most, self.slid) = (0, true); Mode::Many };
                    }
                    Mode::Many => { self.slid |= phase == TouchPhase::Cancel; if told { out.push(e) } }
                    _ => {}
                }
                if self.down.is_empty() && self.mode == Mode::Many {
                    if self.most > 1 { out.push(Event::PointerGone) }
                    if !self.slid && now - self.since < TAP {
                        if let Some(s) = match self.most { 2 => Some(Said::Undo), 3 => Some(Said::Redo), _ => None } { self.step(None, out); self.step(Some(s), out) }
                    }
                    self.mode = Mode::Idle;
                }
            }
        }
    }
    /// Another finger landed: egui follows them all (it zooms by their spread), about their middle.
    fn many(&mut self, e: Event, now: f64, out: &mut Vec<Event>) {
        // A tap is timed from the last finger to land.
        (self.mode, self.most, self.since) = (Mode::Many, self.most.max(self.down.len()), now);
        self.down.iter_mut().for_each(|f| f.told = true);
        self.apart.clear();
        if let [a, b] = &self.down[..] { self.spread = a.at.distance(b.at) }
        out.push(e);
        let sum = self.down.iter().fold(Vec2::ZERO, |s, f| s + f.at.to_vec2());
        // The pointer shows which panel the fingers are on.
        out.push(Event::PointerMoved((sum / self.down.len() as f32).to_pos2()));
    }
}
fn press(pos: Pos2, pressed: bool, modifiers: egui::Modifiers) -> Event { Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers } }
/// The end of touch `id`, on the screen `like` comes from.
fn over(like: &Event, id: TouchId, pos: Pos2) -> Event {
    let device_id = if let Event::Touch { device_id, .. } = like { *device_id } else { egui::TouchDeviceId(0) };
    Event::Touch { device_id, id, phase: TouchPhase::End, pos, force: None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, PointerButton, RawInput, TouchDeviceId};
    /// Frames of 10 ms; fingers have no force, pens have one.
    struct Desk { t: Touches, now: f64, said: Vec<Said>, seen: Vec<Event>, nav: Vec<Nav>, scrolled: Vec2 }
    impl Desk {
        fn new(long: bool) -> Self { Desk { t: Touches { long, twice: long, ..Default::default() }, now: 1.0, said: vec![], seen: vec![], nav: vec![], scrolled: Vec2::ZERO } }
        fn frame(&mut self, events: Vec<Event>) {
            self.now += 0.01;
            let mut raw = RawInput { time: Some(self.now), events, ..Default::default() };
            self.t.hook(&mut raw, false, |p| (p.x > 1000.0).then_some(false));
            self.scrolled += self.t.scroll();
            self.said.extend(self.t.said());
            self.nav.extend(self.t.nav());
            self.seen.extend(raw.events);
        }
        fn rest(&mut self, s: f64) { for _ in 0..(s * 100.0) as usize { self.frame(vec![]) } }
        /// The window makes a pointer of a lone first touch.
        fn touch(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32, force: Option<f32>) { self.frame(vec![Event::Touch { device_id: TouchDeviceId(0), id: TouchId(id), phase, pos: pos2(x, y), force }, Event::PointerMoved(pos2(x, y))]) }
        fn presses(&self, b: PointerButton) -> usize { self.seen.iter().filter(|e| matches!(e, Event::PointerButton { button, pressed: true, .. } if *button == b)).count() }
    }
    use TouchPhase::{End, Move, Start};
    fn tap(d: &mut Desk, n: u64, gap: f64) {
        for i in 0..n { d.touch(i, Start, 100.0 + 50.0 * i as f32, 100.0, None); if i + 1 < n { d.rest(gap) } }
        d.rest(0.05);
        for i in 0..n { d.touch(i, End, 100.0 + 50.0 * i as f32, 100.0, None) }
        d.rest(0.1);
    }
    #[cfg(not(windows))]
    #[test]
    fn two_fingers_undo_and_three_redo_without_drawing() {
        for (n, s) in [(2, Said::Undo), (3, Said::Redo)] {
            let mut d = Desk::new(false);
            tap(&mut d, n, 0.02);
            assert_eq!((&d.said[..], d.presses(PointerButton::Primary)), (&[s][..], 0));
            // Again, at once; four fingers say nothing.
            tap(&mut d, n, 0.0);
            tap(&mut d, 4, 0.0);
            assert_eq!(d.said, [s, s]);
        }
        // The second finger is late: the stroke begun is seen, then let go, before the undo.
        let mut d = Desk::new(false);
        tap(&mut d, 2, 0.2);
        assert_eq!((&d.said[..], d.presses(PointerButton::Primary)), (&[Said::LetGo, Said::Undo][..], 1));
        assert!(!d.seen.iter().any(|e| matches!(e, Event::PointerButton { pressed: true, .. })) || d.seen.iter().any(|e| matches!(e, Event::PointerButton { pressed: false, .. })), "released");
        // Too long, or slid: nothing.
        let mut d = Desk::new(false);
        d.touch(1, Start, 0.0, 0.0, None);
        d.touch(2, Start, 50.0, 0.0, None);
        d.rest(0.8);
        d.touch(1, End, 0.0, 0.0, None);
        d.touch(2, End, 50.0, 0.0, None);
        assert_eq!(d.said, []);
    }
    #[cfg(not(windows))]
    #[test]
    fn a_finger_alone_draws_all_it_did() {
        let mut d = Desk::new(false);
        d.touch(1, Start, 0.0, 0.0, None);
        assert!(d.seen.is_empty() && d.t.wait(d.now).is_some_and(|s| s <= WAIT), "held back");
        for i in 1..30 { d.touch(1, Move, i as f32 * 3.0, 0.0, None) }
        d.touch(1, End, 87.0, 0.0, None);
        let moves = d.seen.iter().filter(|e| matches!(e, Event::PointerMoved(_))).count();
        assert_eq!((moves, d.presses(PointerButton::Primary), d.said.len()), (29, 1, 0));
        // A quick tap is a click.
        let mut d = Desk::new(false);
        tap(&mut d, 1, 0.0);
        assert!(matches!(d.seen[..], [Event::PointerButton { pressed: true, .. }, Event::Touch { .. }, Event::PointerButton { pressed: false, .. }, Event::PointerGone, Event::Touch { .. }]), "{:?}", d.seen);
    }
    #[cfg(not(windows))]
    #[test]
    fn two_fingers_move_zoom_and_turn() {
        let mut d = Desk::new(false);
        d.touch(1, Start, 100.0, 100.0, None);
        d.touch(2, Start, 200.0, 100.0, None);
        // Apart, to twice the distance, then both down.
        for i in 1..=50 { d.touch(1, Move, 100.0 - i as f32, 100.0, None); d.touch(2, Move, 200.0 + i as f32, 100.0, None) }
        let zoom: f32 = d.nav.iter().map(|n| n.zoom).product();
        assert!((1.5..2.01).contains(&zoom) && d.nav.iter().all(|n| n.turn == 0.0), "{zoom}");
        d.nav.clear();
        for i in 1..=50 { d.touch(1, Move, 50.0, 100.0 + i as f32, None); d.touch(2, Move, 250.0, 100.0 + i as f32, None) }
        let s = d.nav.iter().fold(Vec2::ZERO, |s, n| s + n.shift);
        assert!((s.y - 50.0).abs() < 0.1 && s.x.abs() < 0.1 && d.nav.iter().map(|n| n.turn).sum::<f32>().abs() < 0.02, "{s:?}");
        // A quarter turn about their middle, less what it takes to begin.
        d.nav.clear();
        for i in 1..=90 { let (s, c) = (i as f32).to_radians().sin_cos(); d.touch(1, Move, 150.0 - 100.0 * c, 150.0 - 100.0 * s, None); d.touch(2, Move, 150.0 + 100.0 * c, 150.0 + 100.0 * s, None) }
        let t = d.nav.iter().map(|n| n.turn).sum::<f32>().to_degrees();
        assert!((80.0..90.1).contains(&t), "{t}");
        d.touch(1, End, 0.0, 0.0, None);
        d.touch(2, End, 0.0, 0.0, None);
        assert_eq!((d.presses(PointerButton::Primary), d.said.len()), (0, 0));
    }
    #[cfg(not(windows))]
    #[test]
    fn a_quick_pinch_shows_the_whole_view() {
        // Closer in so many frames (two events each), by so many points a side, lifted together or not.
        let pinch = |frames: usize, by: f32, together: bool, still: f64| {
            let mut d = Desk::new(false);
            d.touch(1, Start, 100.0, 100.0, None);
            d.touch(2, Start, 300.0, 100.0, None);
            for i in 1..=frames { let x = by * i as f32 / frames as f32; d.touch(1, Move, 100.0 + x, 100.0, None); d.touch(2, Move, 300.0 - x, 100.0, None) }
            d.rest(still);
            let end = |id, x| Event::Touch { device_id: TouchDeviceId(0), id: TouchId(id), phase: End, pos: pos2(x, 100.0), force: None };
            if together { d.frame(vec![end(1, 100.0 + by), end(2, 300.0 - by)]) } else { d.frame(vec![end(1, 100.0 + by)]); d.frame(vec![end(2, 300.0 - by)]) }
            d.rest(0.1);
            assert!(d.said.is_empty() && d.t.mode == Mode::Idle);
            d.nav.iter().filter(|n| n.fit).count()
        };
        assert_eq!((pinch(8, 70.0, false, 0.0), pinch(8, 70.0, true, 0.0)), (1, 1));
        assert_eq!((pinch(40, 70.0, false, 0.0), pinch(8, 35.0, false, 0.0), pinch(8, -70.0, true, 0.0), pinch(8, 70.0, true, 0.1)), (0, 0, 0, 0), "slow, small, apart, at rest before they lift");
    }
    /// Lists are right of 1000 here, and go up and down.
    #[cfg(not(windows))]
    #[test]
    fn a_finger_scrolls_lists() {
        // Quick, over anything: the list follows, then glides on, and nothing is pressed.
        let mut d = Desk::new(false);
        d.touch(1, Start, 1100.0, 500.0, None);
        for i in 1..=10 { d.touch(1, Move, 1100.0, 500.0 - 8.0 * i as f32, None) }
        assert!((-81.0..=-64.0).contains(&d.scrolled.y), "{:?}", d.scrolled);
        d.touch(1, End, 1100.0, 420.0, None);
        let (at, now) = (d.scrolled.y, d.now);
        assert!(d.t.wait(now) == Some(0.0));
        d.rest(2.0);
        assert!(d.scrolled.y < at - 100.0 && d.t.wait(d.now).is_none() && d.presses(PointerButton::Primary) == 0, "{:?}", d.scrolled);
        assert!(matches!(d.seen.last(), Some(Event::PointerGone)));
        // A finger stops it.
        d.touch(1, Start, 1100.0, 500.0, None);
        for i in 1..=10 { d.touch(1, Move, 1100.0, 500.0 - 8.0 * i as f32, None) }
        d.touch(1, End, 1100.0, 420.0, None);
        d.touch(1, Start, 1100.0, 420.0, None);
        let at = d.scrolled.y;
        d.rest(0.2);
        d.touch(1, End, 1100.0, 420.0, None);
        d.rest(0.2);
        assert_eq!((d.scrolled.y, d.presses(PointerButton::Primary)), (at, 0));
        // A tap clicks; across, or held first, it is a drag, all of it.
        let mut d = Desk::new(false);
        d.touch(1, Start, 1100.0, 500.0, None);
        d.touch(1, End, 1100.0, 500.0, None);
        d.rest(0.1);
        assert_eq!(d.presses(PointerButton::Primary), 1);
        for held in [0.0, 0.5] {
            let mut d = Desk::new(false);
            d.touch(1, Start, 1100.0, 500.0, None);
            d.rest(held);
            for i in 1..=10 { let k = 4.0 * i as f32; d.touch(1, Move, if held > 0.0 { 1100.0 } else { 1100.0 + k }, if held > 0.0 { 500.0 + k } else { 500.0 }, None) }
            d.touch(1, End, 1100.0, 500.0, None);
            d.rest(0.1);
            assert_eq!((d.presses(PointerButton::Primary), d.scrolled), (1, Vec2::ZERO));
        }
    }
    #[test]
    fn a_pen_goes_through_untouched() {
        let mut d = Desk::new(false);
        let pen = |phase, x: f32, force| Event::Touch { device_id: TouchDeviceId(0), id: TouchId(9), phase, pos: pos2(x, 0.0), force };
        let mut given = vec![];
        for e in [vec![pen(Start, 0.0, Some(0.2)), Event::PointerMoved(pos2(0.0, 0.0)), press(pos2(0.0, 0.0), true, Default::default())], vec![pen(Move, 5.0, Some(0.4)), Event::PointerMoved(pos2(5.0, 0.0))], vec![pen(End, 5.0, None), press(pos2(5.0, 0.0), false, Default::default()), Event::PointerGone]] { given.extend(e.clone()); d.frame(e) }
        assert_eq!(d.seen, given);
    }
    #[cfg(not(windows))]
    #[test]
    fn a_palm_does_not_stop_the_pen_or_the_mouse() {
        // The mouse button is down, then a palm: only the mouse is seen.
        let mut d = Desk::new(false);
        d.frame(vec![press(pos2(1.0, 1.0), true, Default::default())]);
        d.touch(1, Start, 50.0, 50.0, None);
        d.frame(vec![Event::PointerMoved(pos2(9.0, 1.0))]);
        d.touch(1, End, 50.0, 50.0, None);
        d.frame(vec![press(pos2(9.0, 1.0), false, Default::default())]);
        assert_eq!((d.seen.len(), d.said.len()), (3, 0), "{:?}", d.seen);
        // The palm first: what it began is let go, and the pen draws from where it lands.
        let mut d = Desk::new(false);
        d.touch(1, Start, 50.0, 50.0, None);
        d.rest(0.3);
        for i in 0..10 { d.touch(2, if i == 0 { Start } else { Move }, 200.0 + i as f32, 0.0, Some(0.5)) }
        d.touch(2, End, 209.0, 0.0, None);
        d.touch(1, End, 50.0, 50.0, None);
        d.rest(0.1);
        assert_eq!(d.said, [Said::LetGo]);
        let at: Vec<f32> = d.seen.iter().filter_map(|e| match e { Event::PointerButton { pos, pressed: true, .. } => Some(pos.x), _ => None }).collect();
        assert_eq!(at, [50.0, 200.0]);
    }
    /// A Mac with a touch screen: long presses count, and the pen of a tablet comes as the mouse.
    #[cfg(not(windows))]
    #[test]
    fn a_palm_does_not_cut_a_stroke_of_the_mouse() {
        let mut d = Desk::new(true);
        d.t.twice = false;
        let at = |i: usize| pos2(10.0 * i as f32, 300.0);
        d.frame(vec![Event::PointerMoved(at(0)), press(at(0), true, Default::default())]);
        for i in 1..=20 {
            let mut e = vec![Event::PointerMoved(at(i))];
            if i >= 5 { e.push(Event::Touch { device_id: TouchDeviceId(0), id: TouchId(9), phase: if i == 5 { Start } else { Move }, pos: pos2(500.0, 500.0), force: None }) }
            d.frame(e);
        }
        d.frame(vec![press(at(20), false, Default::default())]);
        let moves = d.seen.iter().filter(|e| matches!(e, Event::PointerMoved(p) if p.y == 300.0)).count();
        assert_eq!((moves, d.presses(PointerButton::Primary), d.presses(PointerButton::Secondary), d.said.len()), (21, 1, 0, 0));
    }
    #[cfg(not(windows))]
    #[test]
    fn a_long_press_is_a_right_click_only_in_place() {
        let mut d = Desk::new(true);
        d.touch(1, Start, 50.0, 50.0, Some(0.5));
        d.rest(1.0);
        d.touch(1, End, 50.0, 50.0, None);
        assert_eq!((d.presses(PointerButton::Secondary), &d.said[..]), (1, &[Said::LetGo][..]));
        // A slow stroke with a pause in it, and the same without long presses.
        for (long, moves) in [(true, true), (false, false)] {
            let mut d = Desk::new(long);
            d.touch(1, Start, 50.0, 50.0, Some(0.5));
            d.rest(0.3);
            if moves { d.touch(1, Move, 60.0, 50.0, Some(0.5)) }
            d.rest(2.0);
            d.touch(1, End, 60.0, 50.0, None);
            assert_eq!((d.presses(PointerButton::Secondary), d.said.len()), (0, 0));
        }
    }
}

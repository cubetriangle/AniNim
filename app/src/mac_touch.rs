//! The touch screen of a Mac. Its fingers are told only to a gesture recogniser of the app's own;
//! the window (winit) has none, and would get a mouse and a trackpad made of them. The recogniser
//! below only notes them down; `Told::hook` puts them in a frame's events as other systems do, and
//! `touch.rs` does the rest.
use eframe::egui::{self, Event, Pos2, TouchId, TouchPhase};

/// What the fingers did since the last frame, in points of the window (before the interface scale).
#[derive(Default)]
pub struct Told { new: Vec<(u64, TouchPhase, Pos2)>, down: Vec<u64>, /** When the last one lifted. */ last: Option<f64> }
impl Told {
    pub fn say(&mut self, id: u64, phase: TouchPhase, at: Pos2) {
        self.down.retain(|d| *d != id);
        if matches!(phase, TouchPhase::Start | TouchPhase::Move) { self.down.push(id) }
        self.new.push((id, phase, at));
    }
    pub fn hook(&mut self, raw: &mut egui::RawInput, scale: f32) {
        /// The system's own mouse made of a finger comes no later than this after it lifts.
        const AFTER: f64 = 0.3;
        let now = raw.time.unwrap_or(0.0);
        if !self.down.is_empty() || !self.new.is_empty() { self.last = Some(now) }
        if self.last.is_none_or(|t| now - t > AFTER) { self.last = None; return }
        // A release always goes through: the button may have been down before.
        raw.events.retain(|e| !matches!(e, Event::PointerMoved(_) | Event::PointerButton { pressed: true, .. } | Event::MouseWheel { .. } | Event::Zoom(_)));
        raw.events.extend(self.new.drain(..).map(|(id, phase, at)| Event::Touch { device_id: egui::TouchDeviceId(0), id: TouchId(id), phase, pos: (at.to_vec2() / scale).to_pos2(), force: None }));
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObjectProtocol};
    use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{NSEvent, NSGestureRecognizer, NSGestureRecognizerState as State, NSTouchPhase, NSTouchType, NSTouchTypeMask, NSView};
    use objc2_foundation::NSPoint;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct Seen { told: RefCell<Told>, /** The system's name of each finger down, and ours. */ names: RefCell<Vec<(Retained<AnyObject>, u64)>>, next: Cell<u64>, at: Cell<NSPoint>, ctx: RefCell<Option<egui::Context>> }

    define_class!(
        // SAFETY: made for subclasses, and nothing is done when it is dropped.
        #[unsafe(super(NSGestureRecognizer))]
        #[thread_kind = MainThreadOnly]
        #[name = "AniNimFingers"]
        #[ivars = Seen]
        struct Fingers;

        impl Fingers {
            #[unsafe(method(touchesBeganWithEvent:))]
            fn began(&self, e: &NSEvent) { self.take(e, NSTouchPhase::Began, TouchPhase::Start) }
            #[unsafe(method(touchesMovedWithEvent:))]
            fn moved(&self, e: &NSEvent) { self.take(e, NSTouchPhase::Moved, TouchPhase::Move) }
            #[unsafe(method(touchesEndedWithEvent:))]
            fn ended(&self, e: &NSEvent) { self.take(e, NSTouchPhase::Ended, TouchPhase::End) }
            #[unsafe(method(touchesCancelledWithEvent:))]
            fn cancelled(&self, e: &NSEvent) { self.take(e, NSTouchPhase::Cancelled, TouchPhase::Cancel) }
            #[unsafe(method(reset))]
            fn start_again(&self) {
                // Fingers the system took away without a word.
                self.forget();
                let _: () = unsafe { msg_send![super(self), reset] };
            }
            /// The system asks where the gesture is; without this it is told nowhere.
            #[unsafe(method(locationInView:))]
            fn place(&self, view: Option<&NSView>) -> NSPoint {
                let at = self.ivars().at.get();
                self.view().map_or(at, |own| own.convertPoint_toView(at, view))
            }
            // The mouse is none of its business.
            #[unsafe(method(mouseDown:))]
            fn mouse(&self, _: &NSEvent) { self.setState(State::Failed) }
            #[unsafe(method(rightMouseDown:))]
            fn right_mouse(&self, _: &NSEvent) { self.setState(State::Failed) }
            #[unsafe(method(otherMouseDown:))]
            fn other_mouse(&self, _: &NSEvent) { self.setState(State::Failed) }
        }
    );

    impl Fingers {
        fn new(ctx: &egui::Context, mtm: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(Seen { ctx: RefCell::new(Some(ctx.clone())), ..Default::default() });
            // SAFETY: the initialiser of the class above, with neither a target nor an action.
            unsafe { msg_send![super(this), initWithTarget: None::<&AnyObject>, action: None::<objc2::runtime::Sel>] }
        }
        fn repaint(&self) { if let Some(c) = &*self.ivars().ctx.borrow() { c.request_repaint() } }
        fn forget(&self) {
            let s = self.ivars();
            let left = std::mem::take(&mut *s.names.borrow_mut());
            if left.is_empty() { return }
            let at = egui::pos2(s.at.get().x as f32, s.at.get().y as f32);
            for (_, id) in left { s.told.borrow_mut().say(id, TouchPhase::Cancel, at) }
            self.repaint();
        }
        fn take(&self, e: &NSEvent, which: NSTouchPhase, phase: TouchPhase) {
            let Some(view) = self.view() else { return };
            let s = self.ivars();
            for t in e.allTouches().iter().filter(|t| t.r#type() == NSTouchType::Direct && t.phase() == which) {
                let mut at = t.locationInView(Some(&view));
                s.at.set(at);
                if !view.isFlipped() { at.y = view.bounds().size.height - at.y }
                let name = t.identity();
                let mut names = s.names.borrow_mut();
                // SAFETY: `isEqual:` is every object's.
                let known = names.iter().position(|(n, _)| unsafe { msg_send![&**n, isEqual: &*name] });
                let id = match (known, phase) {
                    (Some(i), TouchPhase::End | TouchPhase::Cancel) => names.remove(i).1,
                    (Some(i), _) => names[i].1,
                    (None, TouchPhase::Start) => { let id = s.next.get() + 1; s.next.set(id); names.push((name, id)); id }
                    // One that began elsewhere.
                    (None, _) => continue,
                };
                s.told.borrow_mut().say(id, phase, egui::pos2(at.x as f32, at.y as f32));
            }
            // It must end, or the system holds every other gesture back.
            let none = s.names.borrow().is_empty();
            let fresh = self.state() == State::Possible;
            self.setState(match phase {
                TouchPhase::Cancel if none => State::Cancelled,
                _ if none && fresh => State::Failed,
                _ if none => State::Ended,
                _ if fresh => State::Began,
                _ => State::Changed,
            });
            self.repaint();
        }
    }

    thread_local! { static ONE: RefCell<Option<Retained<Fingers>>> = const { RefCell::new(None) } }
    /// Follows the fingers on the app's window. Macs before macOS 27 have no touch screen: nothing
    /// changes there.
    pub fn start(cc: &eframe::CreationContext) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(RawWindowHandle::AppKit(h)) = cc.window_handle().map(|h| h.as_raw()) else { return };
        let Some(mtm) = MainThreadMarker::new() else { return };
        // SAFETY: the window's view, alive while the window is, on the main thread.
        let view: &NSView = unsafe { h.ns_view.cast().as_ref() };
        if !view.respondsToSelector(sel!(exclusiveGestureBehavior)) { return }
        let f = Fingers::new(&cc.egui_ctx, mtm);
        f.setAllowedTouchTypes(NSTouchTypeMask::Direct);
        f.setDelaysPrimaryMouseButtonEvents(false);
        f.setDelaysSecondaryMouseButtonEvents(false);
        f.setDelaysOtherMouseButtonEvents(false);
        view.addGestureRecognizer(&f);
        ONE.with(|o| *o.borrow_mut() = Some(f));
    }
    pub fn hook(ctx: &egui::Context, raw: &mut egui::RawInput) { ONE.with(|o| if let Some(f) = &*o.borrow() { f.ivars().told.borrow_mut().hook(raw, ctx.zoom_factor()) }) }
}
#[cfg(target_os = "macos")]
pub use mac::{hook, start};

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;
    /// The fingers of a Mac give a stroke, and the mouse the system makes of them is left out.
    #[test]
    fn fingers_replace_the_mouse_made_of_them() {
        let (mut told, mut touches) = (Told::default(), crate::touch::Touches::default());
        let mut frame = |told: &mut Told, time: f64, events: Vec<Event>| {
            let mut raw = egui::RawInput { time: Some(time), events, ..Default::default() };
            told.hook(&mut raw, 2.0);
            let touched = raw.events.iter().filter(|e| matches!(e, Event::Touch { .. })).count();
            let rest = raw.events.len() - touched;
            touches.hook(&mut raw, false, |_| None);
            (touched, rest)
        };
        assert_eq!(frame(&mut told, 1.0, vec![Event::PointerMoved(pos2(1.0, 1.0))]), (0, 1), "the mouse alone");
        told.say(1, TouchPhase::Start, pos2(10.0, 10.0));
        assert_eq!(frame(&mut told, 1.1, vec![Event::PointerMoved(pos2(5.0, 5.0)), Event::Zoom(1.1)]), (1, 0));
        assert_eq!(frame(&mut told, 5.0, vec![Event::PointerMoved(pos2(5.0, 5.0))]), (0, 0), "still down");
        told.say(1, TouchPhase::End, pos2(10.0, 10.0));
        assert_eq!(frame(&mut told, 5.1, vec![]), (1, 0));
        assert_eq!(frame(&mut told, 5.2, vec![Event::PointerMoved(pos2(5.0, 5.0))]), (0, 0));
        assert_eq!(frame(&mut told, 5.6, vec![Event::PointerMoved(pos2(5.0, 5.0))]), (0, 1), "the mouse again");
    }
}

//! Linux: the pinch and the turn of a trackpad, which winit does not pass on. Asked for beside it,
//! in a thread: from Wayland on the app's own connection, from X11 (input 2.4) on another one.
use crate::trackpad::{bin, Told};
use eframe::egui::vec2;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};

pub fn start(cc: &eframe::CreationContext) {
    let run = |f: Box<dyn FnOnce() + Send>| { let _ = std::thread::Builder::new().name("trackpad".into()).spawn(f); };
    match (cc.display_handle().map(|h| h.as_raw()), cc.window_handle().map(|h| h.as_raw())) {
        (Ok(RawDisplayHandle::Wayland(d)), _) => {
            // SAFETY: the display of the app, open as long as it runs.
            let c = wayland_client::Connection::from_backend(unsafe { wayland_backend::client::Backend::from_foreign_display(d.display.as_ptr().cast()) });
            let gestures = c.clone();
            run(Box::new(move || { let _ = wayland::listen(gestures); }));
            if let Ok(RawWindowHandle::Wayland(w)) = cc.window_handle().map(|h| h.as_raw()) {
                let window = w.surface.as_ptr() as usize;
                run(Box::new(move || { let _ = crate::linux_pen::wayland::listen(c, Some(window)); }));
            }
        }
        (_, Ok(RawWindowHandle::Xlib(w))) => { run(Box::new(move || { let _ = x11(w.window as u32); })); run(Box::new(|| { let _ = crate::linux_pen::x11(); })) }
        (_, Ok(RawWindowHandle::Xcb(w))) => { run(Box::new(move || { let _ = x11(w.window.get()); })); run(Box::new(|| { let _ = crate::linux_pen::x11(); })) }
        _ => {}
    }
}

/// A gesture tells its zoom since its beginning; `last` is the one before.
fn step(last: &mut f64, scale: f64, degrees: f64, dx: f64, dy: f64) -> Told {
    let zoom = if scale > 0.0 && *last > 0.0 { scale / *last } else { 1.0 };
    if scale > 0.0 { *last = scale }
    Told { zoom: zoom as f32, turn: degrees.to_radians() as f32, shift: vec2(dx as f32, dy as f32), sure: false, held: true }
}

fn x11(window: u32) -> Result<(), Box<dyn std::error::Error>> {
    use x11rb::connection::Connection;
    use x11rb::protocol::{xinput::*, Event};
    let (c, _) = x11rb::connect(None)?;
    let v = c.xinput_xi_query_version(2, 4)?.reply()?;
    if (v.major_version, v.minor_version) < (2, 4) { return Ok(()) }
    let mask = [GESTURE_PINCH_BEGIN_EVENT, GESTURE_PINCH_UPDATE_EVENT, GESTURE_PINCH_END_EVENT].iter().fold(0u32, |m, e| m | 1 << e);
    // 1: every main pointer.
    c.xinput_xi_select_events(window, &[EventMask { deviceid: 1, mask: vec![mask.into()] }])?.check()?;
    let real = |v: i32| v as f64 / 65536.0;
    let mut last = 1.0;
    loop {
        match c.wait_for_event()? {
            Event::XinputGesturePinchBegin(_) => last = 1.0,
            Event::XinputGesturePinchUpdate(e) => {
                let k = bin::scale() as f64;
                bin::put(step(&mut last, real(e.scale), real(e.delta_angle), real(e.delta_x) / k, real(e.delta_y) / k));
            }
            _ => {}
        }
    }
}

pub mod wayland {
    use super::*;
    use wayland_client::protocol::{wl_pointer::WlPointer, wl_registry::{self, WlRegistry}, wl_seat::{self, WlSeat}};
    use wayland_client::{delegate_noop, Connection, Dispatch, Proxy, QueueHandle, WEnum};
    use wayland_protocols::wp::pointer_gestures::zv1::client::{zwp_pointer_gesture_pinch_v1::{self as pinch, ZwpPointerGesturePinchV1}, zwp_pointer_gestures_v1::ZwpPointerGesturesV1};

    struct Pads { gestures: Option<ZwpPointerGesturesV1>, seats: Vec<(WlSeat, Option<ZwpPointerGesturePinchV1>, bool)>, last: f64 }
    pub fn listen(c: Connection) -> Result<(), Box<dyn std::error::Error>> {
        let mut q = c.new_event_queue();
        let _registry = c.display().get_registry(&q.handle(), ());
        let mut p = Pads { gestures: None, seats: vec![], last: 1.0 };
        q.roundtrip(&mut p)?;
        if p.gestures.is_none() { return Ok(()) }
        loop { q.blocking_dispatch(&mut p)?; }
    }
    impl Pads {
        /// A seat's pointer may be told before the gestures are.
        fn ask(&mut self, q: &QueueHandle<Self>) {
            let Some(g) = &self.gestures else { return };
            for (seat, pinch, _) in self.seats.iter_mut().filter(|s| s.2 && s.1.is_none()) {
                *pinch = Some(g.get_pinch_gesture(&seat.get_pointer(q, ()), q, ()));
            }
        }
    }
    impl Dispatch<WlRegistry, ()> for Pads {
        fn event(p: &mut Self, r: &WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, q: &QueueHandle<Self>) {
            let wl_registry::Event::Global { name, interface, .. } = e else { return };
            if interface == WlSeat::interface().name { p.seats.push((r.bind(name, 1, q, ()), None, false)) }
            else if interface == ZwpPointerGesturesV1::interface().name { p.gestures = Some(r.bind(name, 1, q, ())); p.ask(q) }
        }
    }
    impl Dispatch<WlSeat, ()> for Pads {
        fn event(p: &mut Self, seat: &WlSeat, e: wl_seat::Event, _: &(), _: &Connection, q: &QueueHandle<Self>) {
            let wl_seat::Event::Capabilities { capabilities: WEnum::Value(c) } = e else { return };
            let has = c.contains(wl_seat::Capability::Pointer);
            for s in p.seats.iter_mut().filter(|s| s.0 == *seat) {
                s.2 = has;
                // Another one is asked for if a pointer comes back.
                if !has { if let Some(old) = s.1.take() { old.destroy() } }
            }
            p.ask(q)
        }
    }
    impl Dispatch<ZwpPointerGesturePinchV1, ()> for Pads {
        fn event(p: &mut Self, _: &ZwpPointerGesturePinchV1, e: pinch::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            match e {
                pinch::Event::Begin { .. } => p.last = 1.0,
                pinch::Event::Update { dx, dy, scale, rotation, .. } => bin::put(step(&mut p.last, scale, rotation, dx, dy)),
                _ => {}
            }
        }
    }
    delegate_noop!(Pads: ignore WlPointer);
    delegate_noop!(Pads: ignore ZwpPointerGesturesV1);
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_pinch_is_told_by_steps() {
        let mut last = 1.0;
        let a = super::step(&mut last, 1.5, 10.0, 2.0, 0.0);
        let b = super::step(&mut last, 3.0, 0.0, 0.0, 0.0);
        assert!((a.zoom, b.zoom) == (1.5, 2.0) && (a.turn - 0.1745).abs() < 1e-3 && a.shift.x == 2.0);
    }
}

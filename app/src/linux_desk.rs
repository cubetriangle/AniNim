//! A desktop of a few lines, for the tests: it speaks Wayland to `linux_pad` and `linux_pen` as a
//! real one does, with a trackpad and a pen that nobody has to hold.
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::{Duration, Instant};
use eframe::egui::{self, pos2, Event, PointerButton};
use wayland_protocols::wp::cursor_shape::v1::server::{wp_cursor_shape_device_v1::{self, WpCursorShapeDeviceV1}, wp_cursor_shape_manager_v1::{self, WpCursorShapeManagerV1}};
use wayland_protocols::wp::pointer_gestures::zv1::server::{zwp_pointer_gesture_hold_v1::ZwpPointerGestureHoldV1, zwp_pointer_gesture_pinch_v1::ZwpPointerGesturePinchV1, zwp_pointer_gesture_swipe_v1::ZwpPointerGestureSwipeV1, zwp_pointer_gestures_v1::{self, ZwpPointerGesturesV1}};
use wayland_protocols::wp::tablet::zv2::server::{zwp_tablet_manager_v2::{self, ZwpTabletManagerV2}, zwp_tablet_seat_v2::ZwpTabletSeatV2, zwp_tablet_tool_v2::{self as tool, ZwpTabletToolV2}, zwp_tablet_v2::ZwpTabletV2};
use wayland_server::protocol::{wl_compositor::{self, WlCompositor}, wl_pointer::WlPointer, wl_region::WlRegion, wl_seat::{self, WlSeat}, wl_surface::WlSurface};
use wayland_server::{backend::ClientData, Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource};

#[derive(Default)]
struct Desk { surface: Option<WlSurface>, pen: Option<(ZwpTabletToolV2, ZwpTabletV2)>, pinch: Option<ZwpPointerGesturePinchV1>, shape: Option<u32> }
struct Nobody;
impl ClientData for Nobody {}
macro_rules! global { ($($t:ty),*) => { $(impl GlobalDispatch<$t, ()> for Desk {
    fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, r: New<$t>, _: &(), i: &mut DataInit<'_, Self>) { i.init(r, ()); }
})* } }
macro_rules! quiet { ($($t:ty),*) => { $(impl Dispatch<$t, ()> for Desk {
    fn request(_: &mut Self, _: &Client, _: &$t, _: <$t as Resource>::Request, _: &(), _: &DisplayHandle, _: &mut DataInit<'_, Self>) {}
})* } }
macro_rules! hears { ($t:ty, |$s:ident, $c:ident, $o:ident, $r:ident, $h:ident, $i:ident| $b:block) => { impl Dispatch<$t, ()> for Desk {
    fn request($s: &mut Self, $c: &Client, $o: &$t, $r: <$t as Resource>::Request, _: &(), $h: &DisplayHandle, $i: &mut DataInit<'_, Self>) $b
} } }
global!(ZwpTabletManagerV2, ZwpPointerGesturesV1, WpCursorShapeManagerV1, WlCompositor);
quiet!(WlSurface, WlRegion, WlPointer, ZwpTabletSeatV2, ZwpTabletV2, ZwpTabletToolV2, ZwpPointerGesturePinchV1, ZwpPointerGestureSwipeV1, ZwpPointerGestureHoldV1);
impl GlobalDispatch<WlSeat, ()> for Desk {
    fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, r: New<WlSeat>, _: &(), i: &mut DataInit<'_, Self>) { i.init(r, ()).capabilities(wl_seat::Capability::Pointer) }
}
hears!(WlSeat, |_s, _c, _o, r, _h, i| { if let wl_seat::Request::GetPointer { id } = r { i.init(id, ()); } });
hears!(WlCompositor, |s, _c, _o, r, _h, i| { match r { wl_compositor::Request::CreateSurface { id } => s.surface = Some(i.init(id, ())), wl_compositor::Request::CreateRegion { id } => { i.init(id, ()); } _ => {} } });
hears!(ZwpPointerGesturesV1, |s, _c, _o, r, _h, i| { if let zwp_pointer_gestures_v1::Request::GetPinchGesture { id, .. } = r { s.pinch = Some(i.init(id, ())) } });
hears!(WpCursorShapeManagerV1, |_s, _c, _o, r, _h, i| { if let wp_cursor_shape_manager_v1::Request::GetTabletToolV2 { cursor_shape_device, .. } = r { i.init(cursor_shape_device, ()); } });
hears!(WpCursorShapeDeviceV1, |s, _c, _o, r, _h, _i| { if let wp_cursor_shape_device_v1::Request::SetShape { shape, .. } = r { s.shape = Some(shape.into()) } });
hears!(ZwpTabletManagerV2, |s, c, _o, r, h, i| {
    if let zwp_tablet_manager_v2::Request::GetTabletSeat { tablet_seat, .. } = r {
        let seat = i.init(tablet_seat, ());
        let tablet = c.create_resource::<ZwpTabletV2, _, Desk>(h, 1, ()).unwrap();
        seat.tablet_added(&tablet);
        tablet.done();
        let pen = c.create_resource::<ZwpTabletToolV2, _, Desk>(h, 1, ()).unwrap();
        seat.tool_added(&pen);
        pen.capability(tool::Capability::Pressure);
        pen.done();
        s.pen = Some((pen, tablet));
    }
});

struct Side;
impl wayland_client::Dispatch<wayland_client::protocol::wl_registry::WlRegistry, ()> for Side {
    fn event(_: &mut Self, r: &wayland_client::protocol::wl_registry::WlRegistry, e: wayland_client::protocol::wl_registry::Event, _: &(), _: &wayland_client::Connection, q: &wayland_client::QueueHandle<Self>) {
        if let wayland_client::protocol::wl_registry::Event::Global { name, interface, .. } = e {
            if interface == "wl_compositor" { r.bind::<wayland_client::protocol::wl_compositor::WlCompositor, _, _>(name, 1, q, ()).create_surface(q, ()); }
        }
    }
}
wayland_client::delegate_noop!(Side: ignore wayland_client::protocol::wl_compositor::WlCompositor);
wayland_client::delegate_noop!(Side: ignore wayland_client::protocol::wl_surface::WlSurface);

#[test]
fn a_pen_and_a_pinch_come_through_wayland() {
    let mut display = Display::<Desk>::new().unwrap();
    let mut h = display.handle();
    h.create_global::<Desk, WlCompositor, _>(1, ());
    h.create_global::<Desk, WlSeat, _>(1, ());
    h.create_global::<Desk, ZwpTabletManagerV2, _>(1, ());
    h.create_global::<Desk, ZwpPointerGesturesV1, _>(1, ());
    h.create_global::<Desk, WpCursorShapeManagerV1, _>(1, ());
    let (ours, theirs) = UnixStream::pair().unwrap();
    h.insert_client(ours, Arc::new(Nobody)).unwrap();
    let c = wayland_client::Connection::from_socket(theirs).unwrap();
    let (a, b, own) = (c.clone(), c.clone(), c.clone());
    std::thread::spawn(move || crate::linux_pad::wayland::listen(a).map_err(|e| e.to_string()));
    std::thread::spawn(move || crate::linux_pen::wayland::listen(b, None).map_err(|e| e.to_string()));
    std::thread::spawn(move || { let mut q = own.new_event_queue(); own.display().get_registry(&q.handle(), ()); loop { if q.blocking_dispatch(&mut Side).is_err() { break } } });
    let mut desk = Desk::default();
    let mut until = |desk: &mut Desk, ok: &mut dyn FnMut(&Desk) -> bool| {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            display.dispatch_clients(desk).unwrap();
            display.flush_clients().unwrap();
            if ok(desk) { return }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("the app did not answer");
    };
    until(&mut desk, &mut |d| d.surface.is_some() && d.pen.is_some() && d.pinch.is_some());
    // A stroke: near, down, along, up, away.
    let (pen, tablet) = desk.pen.clone().unwrap();
    pen.proximity_in(1, &tablet, desk.surface.as_ref().unwrap());
    pen.motion(10.0, 20.0);
    pen.frame(0);
    pen.down(2);
    pen.pressure(16384);
    pen.tilt(30.0, 0.0);
    pen.frame(1);
    pen.motion(50.0, 20.0);
    pen.pressure(65535);
    pen.frame(2);
    pen.up();
    pen.proximity_out();
    pen.frame(3);
    let ctx = egui::Context::default();
    let mut raw = egui::RawInput::default();
    until(&mut desk, &mut |_| { crate::linux_pen::hook(&ctx, &mut raw); raw.events.contains(&Event::PointerGone) });
    let button = |x, pressed| Event::PointerButton { pos: pos2(x, 20.0), button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let at = |x| Event::PointerMoved(pos2(x, 20.0));
    assert_eq!(raw.events, vec![at(10.0), at(10.0), button(10.0, true), at(50.0), at(50.0), button(50.0, false), Event::PointerGone]);
    let p = crate::tablet::pen::take();
    assert!(p.len() == 4 && p[0] == 0.0 && (p[1] - 0.25).abs() < 0.01 && p[2] == 1.0 && p[3] == 0.0, "{p:?}, one by move");
    assert!(crate::tablet::ink().flatten().is_some_and(|l| (l[0] - 30.0).abs() < 0.1));
    until(&mut desk, &mut |d| d.shape.is_some());
    // Two fingers that turn, pinch and move, all at once.
    let pinch = desk.pinch.clone().unwrap();
    pinch.begin(1, 0, desk.surface.as_ref().unwrap(), 2);
    pinch.update(1, 4.0, 0.0, 1.5, 10.0);
    pinch.update(2, 0.0, 6.0, 3.0, 5.0);
    pinch.end(3, 3, 0);
    let mut told = crate::trackpad::Told::default();
    until(&mut desk, &mut |_| { told.add(crate::trackpad::bin::take()); told.shift.y > 0.0 });
    assert!((told.zoom - 3.0).abs() < 0.02 && (told.turn.to_degrees() - 15.0).abs() < 0.1 && told.shift == egui::vec2(4.0, 6.0) && told.held, "{told:?}");
}

//! Linux: the pressure and the tilt of a pen, of any tablet the system knows; winit drops them.
//!
//! X11: the pen moves the mouse as before, and its pressure is read beside, from every device that
//! has one. Wayland: an app that asks for the pen gets all of it that way, and no mouse any more;
//! so its moves and buttons are made here too, and its cursor.
use crate::tablet::pen;
use eframe::egui::{self, pos2, CursorIcon, Event, PointerButton, Pos2};
use std::collections::HashMap;
use std::sync::Mutex;

/// What a pen of Wayland did since the last frame.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Did { Move(Pos2), Button(PointerButton, bool), Gone }
static DID: Mutex<(Vec<Did>, Option<egui::Context>)> = Mutex::new((vec![], None));
static CURSOR: Mutex<CursorIcon> = Mutex::new(CursorIcon::Default);
fn lock<T>(m: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

/// Gives the frame what the pen did, as a mouse would have.
pub fn hook(ctx: &egui::Context, raw: &mut egui::RawInput) {
    let mut d = lock(&DID);
    if d.1.is_none() { d.1 = Some(ctx.clone()) }
    let did = std::mem::take(&mut d.0);
    drop(d);
    let z = ctx.zoom_factor();
    let mut at = ctx.pointer_latest_pos().unwrap_or_default();
    let modifiers = raw.modifiers;
    raw.events.extend(did.into_iter().map(|d| match d {
        Did::Move(p) => { at = (p.to_vec2() / z).to_pos2(); Event::PointerMoved(at) }
        Did::Button(button, pressed) => Event::PointerButton { pos: at, button, pressed, modifiers },
        Did::Gone => Event::PointerGone,
    }));
}
/// The cursor the app shows, for a pen of Wayland.
pub fn cursor(c: CursorIcon) { *lock(&CURSOR) = c }

/// The axes of a pen among those of its device: their number, least and most.
#[derive(Clone, Copy, Default)]
struct Axes { press: Option<(u16, f64, f64)>, x: Option<(u16, f64, f64)>, y: Option<(u16, f64, f64)> }
/// Where an axis is among the values told: only those marked in the mask are.
fn place(mask: &[u32], axis: u16) -> Option<usize> {
    let (i, bit) = (axis as usize / 32, axis % 32);
    let word = *mask.get(i)?;
    (word >> bit & 1 == 1).then(|| (mask[..i].iter().map(|w| w.count_ones()).sum::<u32>() + (word & ((1 << bit) - 1)).count_ones()) as usize)
}
pub fn x11() -> Result<(), Box<dyn std::error::Error>> {
    use x11rb::connection::Connection;
    use x11rb::protocol::{xinput::*, xproto::ConnectionExt as _, Event};
    let (c, n) = x11rb::connect(None)?;
    let v = c.xinput_xi_query_version(2, 2)?.reply()?;
    if v.major_version < 2 { return Ok(()) }
    let atom = |s: &str| -> Result<u32, Box<dyn std::error::Error>> { Ok(c.intern_atom(false, s.as_bytes())?.reply()?.atom) };
    let (press, x, y) = (atom("Abs Pressure")?, atom("Abs Tilt X")?, atom("Abs Tilt Y")?);
    let root = c.setup().roots[n].root;
    // Raw events: the others only go to who holds the button.
    let raw = XIEventMask::RAW_MOTION | XIEventMask::RAW_BUTTON_PRESS | XIEventMask::RAW_BUTTON_RELEASE;
    c.xinput_xi_select_events(root, &[EventMask { deviceid: 1, mask: vec![raw] }, EventMask { deviceid: 0, mask: vec![XIEventMask::HIERARCHY] }])?.check()?;
    let real = |v: Fp3232| v.integral as f64 + v.frac as f64 / 4294967296.0;
    let mut known: HashMap<u16, Axes> = HashMap::new();
    // Only the axes that changed are told: the others stay.
    let mut last: HashMap<u16, [f64; 3]> = HashMap::new();
    loop {
        let e = match c.wait_for_event()? {
            Event::XinputRawMotion(e) => e,
            Event::XinputRawButtonPress(e) | Event::XinputRawButtonRelease(e) => e,
            Event::XinputHierarchy(_) => { known.clear(); last.clear(); continue }
            _ => continue,
        };
        if !pen::on() { continue }
        let axes = match known.get(&e.sourceid) {
            Some(a) => *a,
            None => {
                let mut a = Axes::default();
                if let Ok(r) = c.xinput_xi_query_device(e.sourceid)?.reply() {
                    for v in r.infos.iter().flat_map(|d| &d.classes).filter_map(|c| c.data.as_valuator()) {
                        let own = Some((v.number, real(v.min), real(v.max))).filter(|a| a.2 > a.1);
                        if v.label == press { a.press = own } else if v.label == x { a.x = own } else if v.label == y { a.y = own }
                    }
                }
                known.insert(e.sourceid, a);
                a
            }
        };
        let Some(p) = axes.press else { continue };
        let got = |axis: u16| place(&e.valuator_mask, axis).and_then(|i| e.axisvalues.get(i)).map(|v| real(*v));
        let l = last.entry(e.sourceid).or_insert([p.1, 0.0, 0.0]);
        for (i, a) in [Some(p), axes.x, axes.y].into_iter().enumerate() { if let Some(v) = a.and_then(|a| got(a.0)) { l[i] = v } }
        let side = |a: Option<(u16, f64, f64)>, v: f64| a.map(|a| (v / a.2.abs().max(1e-6) * 64.0) as f32);
        // A button tells no move: only what a move will be paired with is.
        if e.event_type != RAW_MOTION_EVENT && got(p.0).is_none() { continue }
        pen::tell(((l[0] - p.1) / (p.2 - p.1)) as f32, side(axes.x, l[1]).zip(side(axes.y, l[2])));
    }
}

pub mod wayland {
    use super::*;
    use wayland_client::backend::ObjectId;
    use wayland_client::protocol::{wl_buffer::WlBuffer, wl_compositor::WlCompositor, wl_registry::{self, WlRegistry}, wl_seat::WlSeat, wl_shm::WlShm, wl_shm_pool::WlShmPool, wl_surface::WlSurface};
    use wayland_client::{delegate_noop, event_created_child, Connection, Dispatch, Proxy, QueueHandle, WEnum};
    use wayland_cursor::CursorTheme;
    use wayland_protocols::wp::cursor_shape::v1::client::{wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1}, wp_cursor_shape_manager_v1::WpCursorShapeManagerV1};
    use wayland_protocols::wp::tablet::zv2::client::{zwp_tablet_manager_v2::ZwpTabletManagerV2, zwp_tablet_pad_group_v2::{self, ZwpTabletPadGroupV2}, zwp_tablet_pad_ring_v2::ZwpTabletPadRingV2, zwp_tablet_pad_strip_v2::ZwpTabletPadStripV2, zwp_tablet_pad_v2::{self, ZwpTabletPadV2}, zwp_tablet_seat_v2::{self, ZwpTabletSeatV2}, zwp_tablet_tool_v2::{self as tool, ZwpTabletToolV2}, zwp_tablet_v2::ZwpTabletV2};

    /// A pen, and what it said since its last `frame`.
    #[derive(Default)]
    struct Pen { here: bool, serial: u32, at: Pos2, moved: bool, down: bool, press: f32, presses: bool, tilt: Option<(f32, f32)>, buttons: Vec<(PointerButton, bool)>, gone: bool, shown: Option<CursorIcon>, shape: Option<WpCursorShapeDeviceV1> }
    struct Pens {
        window: Option<usize>, tablets: Option<ZwpTabletManagerV2>, seats: Vec<(WlSeat, bool)>, pens: HashMap<ObjectId, Pen>,
        shapes: Option<WpCursorShapeManagerV1>, shm: Option<WlShm>, compositor: Option<WlCompositor>, drawn: Option<(CursorTheme, WlSurface)>,
    }
    /// `window`: the surface of the app; what happens on others, such as its frame, is not for it.
    pub fn listen(c: Connection, window: Option<usize>) -> Result<(), Box<dyn std::error::Error>> {
        let mut q = c.new_event_queue();
        let _registry = c.display().get_registry(&q.handle(), ());
        let mut p = Pens { window, tablets: None, seats: vec![], pens: HashMap::new(), shapes: None, shm: None, compositor: None, drawn: None };
        q.roundtrip(&mut p)?;
        if p.tablets.is_none() { return Ok(()) }
        loop { q.blocking_dispatch(&mut p)?; }
    }
    impl Pens {
        fn ask(&mut self, q: &QueueHandle<Self>) {
            let Some(t) = &self.tablets else { return };
            for s in self.seats.iter_mut().filter(|s| !s.1) { t.get_tablet_seat(&s.0, q, ()); s.1 = true }
        }
        /// The cursor of the app under the pen: by its name, or drawn where the desktop knows none.
        fn show(&mut self, tool: &ZwpTabletToolV2, c: &Connection, q: &QueueHandle<Self>) {
            let icon = *lock(&CURSOR);
            let Some(p) = self.pens.get_mut(&tool.id()) else { return };
            if !p.here || p.shown == Some(icon) { return }
            p.shown = Some(icon);
            if icon == CursorIcon::None { tool.set_cursor(p.serial, None, 0, 0); return }
            let (shape, name) = named(icon);
            if let Some(m) = &self.shapes {
                p.shape.get_or_insert_with(|| m.get_tablet_tool_v2(tool, q, ())).set_shape(p.serial, shape);
                return;
            }
            if self.drawn.is_none() {
                if let (Some(shm), Some(k)) = (&self.shm, &self.compositor) {
                    let size = std::env::var("XCURSOR_SIZE").ok().and_then(|s| s.parse().ok()).unwrap_or(24);
                    self.drawn = CursorTheme::load(c, shm.clone(), size).ok().map(|t| (t, k.create_surface(q, ())));
                }
            }
            let Some((theme, surface)) = &mut self.drawn else { return };
            let name = if theme.get_cursor(name).is_some() { name } else { "left_ptr" };
            let Some(image) = theme.get_cursor(name).filter(|c| c.image_count() > 0).map(|c| &c[0]) else { return };
            let ((w, h), (x, y)) = (image.dimensions(), image.hotspot());
            surface.attach(Some(image), 0, 0);
            surface.damage(0, 0, w as i32, h as i32);
            surface.commit();
            tool.set_cursor(p.serial, Some(surface), x as i32, y as i32);
        }
    }
    fn named(c: CursorIcon) -> (Shape, &'static str) {
        use CursorIcon as C;
        match c {
            C::PointingHand => (Shape::Pointer, "pointer"), C::Text => (Shape::Text, "text"), C::VerticalText => (Shape::VerticalText, "vertical-text"),
            C::Crosshair | C::Cell => (Shape::Crosshair, "crosshair"), C::Move | C::AllScroll => (Shape::Move, "move"),
            C::Grab => (Shape::Grab, "grab"), C::Grabbing => (Shape::Grabbing, "grabbing"), C::NotAllowed | C::NoDrop => (Shape::NotAllowed, "not-allowed"),
            C::Wait => (Shape::Wait, "wait"), C::Progress => (Shape::Progress, "progress"), C::Help => (Shape::Help, "help"), C::Copy => (Shape::Copy, "copy"),
            C::ResizeHorizontal | C::ResizeEast | C::ResizeWest => (Shape::EwResize, "ew-resize"), C::ResizeVertical | C::ResizeNorth | C::ResizeSouth => (Shape::NsResize, "ns-resize"),
            C::ResizeNeSw | C::ResizeNorthEast | C::ResizeSouthWest => (Shape::NeswResize, "nesw-resize"), C::ResizeNwSe | C::ResizeNorthWest | C::ResizeSouthEast => (Shape::NwseResize, "nwse-resize"),
            C::ResizeColumn => (Shape::ColResize, "col-resize"), C::ResizeRow => (Shape::RowResize, "row-resize"),
            C::ZoomIn => (Shape::ZoomIn, "zoom-in"), C::ZoomOut => (Shape::ZoomOut, "zoom-out"),
            _ => (Shape::Default, "default"),
        }
    }
    impl Pen {
        /// What the app is told of this frame: one pressure by move, as they are paired.
        fn frame(&mut self) -> Vec<Did> {
            let mut out = vec![];
            let buttons = std::mem::take(&mut self.buttons);
            if self.here && (std::mem::take(&mut self.moved) || !buttons.is_empty()) {
                // A pen without pressure draws at full strength.
                let press = if !self.down { 0.0 } else if self.presses { self.press.max(1e-3) } else { 1.0 };
                pen::tell(press, self.tilt);
                out.push(Did::Move(self.at));
            }
            if self.here || self.gone { out.extend(buttons.into_iter().map(|(b, on)| Did::Button(b, on))) }
            if std::mem::take(&mut self.gone) { self.here = false; self.shown = None; out.push(Did::Gone) }
            out
        }
    }
    impl Dispatch<ZwpTabletToolV2, ()> for Pens {
        fn event(s: &mut Self, t: &ZwpTabletToolV2, e: tool::Event, _: &(), c: &Connection, q: &QueueHandle<Self>) {
            if let tool::Event::Removed = e {
                if let Some(d) = s.pens.remove(&t.id()).and_then(|p| p.shape) { d.destroy() }
                t.destroy();
                return;
            }
            let window = s.window;
            let p = s.pens.entry(t.id()).or_default();
            match e {
                tool::Event::Capability { capability: WEnum::Value(tool::Capability::Pressure) } => p.presses = true,
                tool::Event::ProximityIn { serial, surface, .. } => { p.here = window.is_none_or(|w| surface.id().as_ptr() as usize == w); p.serial = serial; p.shown = None }
                tool::Event::ProximityOut => p.gone = p.here,
                tool::Event::Motion { x, y } => { p.at = pos2(x as f32, y as f32); p.moved = true }
                tool::Event::Pressure { pressure } => p.press = pressure as f32 / 65535.0,
                tool::Event::Tilt { tilt_x, tilt_y } => p.tilt = Some((tilt_x as f32, tilt_y as f32)),
                tool::Event::Down { .. } => { p.down = true; p.buttons.push((PointerButton::Primary, true)) }
                tool::Event::Up => { p.down = false; p.buttons.push((PointerButton::Primary, false)) }
                tool::Event::Button { button, state, .. } => {
                    // The two buttons of the pen, as the desktops have them for a mouse.
                    let b = match button { 0x14b => PointerButton::Middle, 0x14c => PointerButton::Secondary, _ => return };
                    p.buttons.push((b, state == WEnum::Value(tool::ButtonState::Pressed)));
                }
                tool::Event::Frame { .. } => {
                    let did = p.frame();
                    if !did.is_empty() {
                        let mut d = lock(&DID);
                        d.0.extend(did);
                        if let Some(c) = &d.1 { c.request_repaint() }
                    }
                    s.show(t, c, q);
                }
                _ => {}
            }
        }
    }
    impl Dispatch<WlRegistry, ()> for Pens {
        fn event(p: &mut Self, r: &WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, q: &QueueHandle<Self>) {
            let wl_registry::Event::Global { name, interface, .. } = e else { return };
            let is = |i: &str| interface == i;
            if is(WlSeat::interface().name) { p.seats.push((r.bind(name, 1, q, ()), false)) }
            else if is(ZwpTabletManagerV2::interface().name) { p.tablets = Some(r.bind(name, 1, q, ())) }
            else if is(WpCursorShapeManagerV1::interface().name) { p.shapes = Some(r.bind(name, 1, q, ())) }
            else if is(WlShm::interface().name) { p.shm = Some(r.bind(name, 1, q, ())) }
            else if is(WlCompositor::interface().name) { p.compositor = Some(r.bind(name, 1, q, ())) }
            p.ask(q)
        }
    }
    impl Dispatch<ZwpTabletSeatV2, ()> for Pens {
        fn event(_: &mut Self, _: &ZwpTabletSeatV2, _: zwp_tablet_seat_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        event_created_child!(Pens, ZwpTabletSeatV2, [
            zwp_tablet_seat_v2::EVT_TABLET_ADDED_OPCODE => (ZwpTabletV2, ()),
            zwp_tablet_seat_v2::EVT_TOOL_ADDED_OPCODE => (ZwpTabletToolV2, ()),
            zwp_tablet_seat_v2::EVT_PAD_ADDED_OPCODE => (ZwpTabletPadV2, ()),
        ]);
    }
    // The keys of the tablet itself are not used, but the desktop makes objects of them.
    impl Dispatch<ZwpTabletPadV2, ()> for Pens {
        fn event(_: &mut Self, _: &ZwpTabletPadV2, _: zwp_tablet_pad_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        event_created_child!(Pens, ZwpTabletPadV2, [zwp_tablet_pad_v2::EVT_GROUP_OPCODE => (ZwpTabletPadGroupV2, ())]);
    }
    impl Dispatch<ZwpTabletPadGroupV2, ()> for Pens {
        fn event(_: &mut Self, _: &ZwpTabletPadGroupV2, _: zwp_tablet_pad_group_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        event_created_child!(Pens, ZwpTabletPadGroupV2, [
            zwp_tablet_pad_group_v2::EVT_RING_OPCODE => (ZwpTabletPadRingV2, ()),
            zwp_tablet_pad_group_v2::EVT_STRIP_OPCODE => (ZwpTabletPadStripV2, ()),
        ]);
    }
    delegate_noop!(Pens: ignore ZwpTabletPadRingV2);
    delegate_noop!(Pens: ignore ZwpTabletPadStripV2);
    delegate_noop!(Pens: ignore ZwpTabletV2);
    delegate_noop!(Pens: ignore ZwpTabletManagerV2);
    delegate_noop!(Pens: ignore WpCursorShapeManagerV1);
    delegate_noop!(Pens: ignore WpCursorShapeDeviceV1);
    delegate_noop!(Pens: ignore WlSeat);
    delegate_noop!(Pens: ignore WlShm);
    delegate_noop!(Pens: ignore WlShmPool);
    delegate_noop!(Pens: ignore WlBuffer);
    delegate_noop!(Pens: ignore WlCompositor);
    delegate_noop!(Pens: ignore WlSurface);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_axis_is_found_among_those_told() {
        assert_eq!([0, 1, 2, 3, 33].map(|a| place(&[0b1101, 0b10], a)), [Some(0), None, Some(1), Some(2), Some(3)]);
        assert_eq!(place(&[1], 40), None);
    }
}

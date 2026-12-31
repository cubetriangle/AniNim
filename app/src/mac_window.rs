//! The window of a Mac: no title bar of the system. The app goes up to the top edge, with the three
//! buttons of the window in the card of the menus; the empty parts of the top row move the window.
//! The turn of two fingers on the trackpad is listened to here too: the window library drops it.
use block2::RcBlock;
use eframe::egui;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, Sel};
use objc2::{msg_send, sel};
use objc2_app_kit::{NSEvent, NSEventMask, NSView, NSWindowButton, NSWindowStyleMask};
use objc2_foundation::NSPoint;
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;

thread_local! {
    static VIEW: RefCell<Option<Retained<NSView>>> = const { RefCell::new(None) };
    static TURN: Cell<f32> = const { Cell::new(0.0) };
    static MOVED: Cell<bool> = const { Cell::new(false) };
}
/// Left of the first button, between two, and the room they take, in points of the system.
const LEFT: f64 = 20.0;
const STEP: f64 = 20.0;
const ROOM: f32 = 74.0;

pub fn viewport(v: egui::ViewportBuilder) -> egui::ViewportBuilder { v.with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false) }

extern "C-unwind" fn never(_: NonNull<AnyObject>, _: Sel) -> Bool { Bool::NO }

pub fn start(cc: &eframe::CreationContext) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(RawWindowHandle::AppKit(h)) = cc.window_handle().map(|h| h.as_raw()) else { return };
    // SAFETY: the window's view, alive while the window is, on the main thread.
    let Some(view) = (unsafe { Retained::retain(h.ns_view.as_ptr().cast::<NSView>()) }) else { return };
    // Under the place of the title bar, a drag would move the window even from a button or a slider:
    // the view says no, and `caption` moves it.
    // SAFETY: the method has this signature in NSView; the class of the window library has none of its own.
    unsafe {
        let class: *const objc2::runtime::AnyClass = msg_send![&*view, class];
        let f: extern "C-unwind" fn(NonNull<AnyObject>, Sel) -> Bool = never;
        objc2::ffi::class_addMethod(class.cast_mut(), sel!(mouseDownCanMoveWindow), std::mem::transmute::<extern "C-unwind" fn(NonNull<AnyObject>, Sel) -> Bool, objc2::runtime::Imp>(f), if cfg!(target_arch = "aarch64") { c"B@:".as_ptr() } else { c"c@:".as_ptr() });
    }
    VIEW.with(|v| *v.borrow_mut() = Some(view));
    let ctx = cc.egui_ctx.clone();
    let hear = RcBlock::new(move |e: NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: the event is alive during the call. It gives degrees, against the clock.
        let a = unsafe { e.as_ref() }.rotation();
        TURN.with(|t| t.set(t.get() - a.to_radians()));
        ctx.request_repaint();
        e.as_ptr()
    });
    // SAFETY: the block takes and gives back an event. It listens for as long as the app runs.
    let heard = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::Rotate, &hear) };
    std::mem::forget(heard);
    let hear = RcBlock::new(|e: NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: the event is alive during the call.
        pen(unsafe { e.as_ref() });
        e.as_ptr()
    });
    let all = NSEventMask::TabletPoint | NSEventMask::TabletProximity | NSEventMask::MouseMoved | NSEventMask::LeftMouseDown | NSEventMask::LeftMouseDragged | NSEventMask::LeftMouseUp;
    // SAFETY: as above.
    let heard = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(all, &hear) };
    std::mem::forget(heard);
}
/// The pen of any tablet: its driver makes mouse events that carry a pressure, seen here before the
/// window library makes moves of them.
fn pen(e: &NSEvent) {
    use objc2_app_kit::{NSEventSubtype as S, NSEventType as T};
    thread_local! { static NEAR: Cell<bool> = const { Cell::new(false) }; static LEANS: Cell<bool> = const { Cell::new(false) }; }
    let kind = e.r#type();
    if kind == T::TabletProximity { return NEAR.with(|n| n.set(e.isEnteringProximity())) }
    // The subtype is only asked of mouse events: others have none.
    if kind != T::TabletPoint && e.subtype() != S::TabletPoint && !NEAR.with(|n| n.get()) { return }
    // Told apart, it comes with a mouse event of its own, which is the one that counts.
    if kind == T::TabletPoint { return }
    // Every point of a stroke, not one by picture.
    if kind == T::LeftMouseDown { NSEvent::setMouseCoalescingEnabled(false) }
    if kind == T::LeftMouseUp { NSEvent::setMouseCoalescingEnabled(true) }
    // From -1 to 1, to the right and to the top.
    let t = e.tilt();
    if t.x != 0.0 || t.y != 0.0 { LEANS.with(|l| l.set(true)) }
    let down = kind == T::LeftMouseDown || kind == T::LeftMouseDragged;
    crate::tablet::pen::tell(if down { e.pressure() } else { 0.0 }, LEANS.with(|l| l.get()).then(|| (t.x as f32 * 64.0, t.y as f32 * -64.0)));
}
/// How far two fingers have turned on the trackpad since the last call, in radians, clockwise.
pub fn turned() -> f32 { TURN.with(|t| t.replace(0.0)) }

/// Puts the buttons of the window at the height of the top row, whose middle is at `y`; gives the
/// room they take on its left. None in full screen, where the system hides them.
pub fn buttons(ctx: &egui::Context, y: f32) -> f32 {
    let z = ctx.zoom_factor();
    VIEW.with(|v| {
        let v = v.borrow();
        let Some(window) = v.as_ref().and_then(|v| v.window()) else { return 0.0 };
        if window.styleMask().contains(NSWindowStyleMask::FullScreen) { return 0.0 }
        let list: Vec<_> = [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton].into_iter().filter_map(|b| window.standardWindowButton(b)).collect();
        // The buttons lie in a bar as wide as the window, itself in a frame that is made taller.
        // SAFETY: only read, on the main thread.
        let Some(frame) = list.first().and_then(|b| unsafe { b.superview() }).and_then(|bar| unsafe { bar.superview() }) else { return 0.0 };
        let tall = (2.0 * y * z) as f64;
        let mut r = frame.frame();
        let top = window.frame().size.height - tall;
        if (r.size.height - tall).abs() > 0.5 || (r.origin.y - top).abs() > 0.5 {
            (r.size.height, r.origin.y) = (tall, top);
            frame.setFrame(r);
        }
        for (i, b) in list.iter().enumerate() {
            let r = b.frame();
            let to = NSPoint::new(LEFT + i as f64 * STEP, ((tall - r.size.height) / 2.0).round());
            if (r.origin.x - to.x).abs() > 0.5 || (r.origin.y - to.y).abs() > 0.5 { b.setFrameOrigin(to) }
        }
        ROOM / z
    })
}
/// An empty part of the top row, as a title bar: dragged, it moves the window; a double click makes
/// it as large as the screen, or as it was.
pub fn caption(r: &egui::Response) {
    if r.double_clicked() { let big = r.ctx.input(|i| i.viewport().maximized.unwrap_or(false)); r.ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!big)) }
    else if r.drag_started_by(egui::PointerButton::Primary) { r.ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag); MOVED.with(|m| m.set(true)); r.ctx.request_repaint() }
}
/// The system keeps the release of the button that moved the window: it is told here.
pub fn hook(ctx: &egui::Context, raw: &mut egui::RawInput) {
    if !MOVED.with(|m| m.replace(false)) { return }
    let pos = ctx.pointer_latest_pos().unwrap_or_default();
    raw.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: raw.modifiers });
}

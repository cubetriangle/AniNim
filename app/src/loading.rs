//! The loading screen: the logo of the interface and the app's name, with nothing around, from the first
//! instant of the program until the window appears, finished and in its place.
//!
//! egui can only draw once the graphics card is ready, which is most of the wait, so the logo is
//! a plain Win32 window with a thread of its own. Meanwhile the app's window is kept out of sight
//! (cloaked): Windows would show it empty, then change its size under the eyes.
//!
//! A Mac has windows on one thread only: the logo is put up just before the app's window is made
//! (`hook`). On Linux it is an X11 window, which Wayland desktops show too.
use eframe::egui;

/// Whole pictures in a row, at the window's size, before it is shown. The first frames have the
/// size the window was made with, then settle the scale of the interface.
#[cfg(any(windows, test))]
const ENOUGH: u32 = 3;
/// Shown after this many frames even if its size still does not match.
#[cfg(any(windows, test))]
const AT_MOST: u32 = 60;

/// Whole pictures in a row up to now, at the start of a frame. `drawn` is the size the interface
/// is laid out for, `shown` the size of the last picture that reached the screen: the graphics
/// card can still be at the former size, and the picture then stops short of the window's edges.
#[cfg(any(windows, test))]
fn whole(run: u32, drawn: [f32; 2], shown: Option<[u32; 2]>, window: [u32; 2]) -> u32 {
    let fits = (0..2).all(|i| (drawn[i] - window[i] as f32).abs() < 2.0);
    if fits && shown == Some(window) { run + 1 } else { 0 }
}

/// The interface's logo, with the app's name in small at its bottom left, then its version, smaller still.
#[cfg(not(target_arch = "wasm32"))]
fn named(px: u32) -> Option<tiny_skia::Pixmap> {
    use tiny_skia::{FillRule, Paint, PathBuilder, Transform};
    struct Pen(PathBuilder);
    impl ttf_parser::OutlineBuilder for Pen {
        fn move_to(&mut self, x: f32, y: f32) { self.0.move_to(x, y) }
        fn line_to(&mut self, x: f32, y: f32) { self.0.line_to(x, y) }
        fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) { self.0.quad_to(a, b, x, y) }
        fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) { self.0.cubic_to(a, b, c, d, x, y) }
        fn close(&mut self) { self.0.close() }
    }
    let mut logo = crate::logo_pixels::render_with_corner(px, CORNER)?;
    let mut face = ttf_parser::Face::parse(crate::theme::INTER, 0).ok()?;
    let side = px as f32;
    let (mut x, y) = (side * NAME_AT[0], side * NAME_AT[1]);
    for (text, size, weight, alpha) in [("AniNim", NAME_SIZE, 600.0, 255), (concat!("v", env!("CARGO_PKG_VERSION")), VERSION_SIZE, 500.0, 180)] {
        face.set_variation(ttf_parser::Tag::from_bytes(b"wght"), weight);
        let k = side * size / face.units_per_em() as f32;
        let mut paint = Paint::default();
        paint.set_color_rgba8(255, 255, 255, alpha);
        paint.anti_alias = true;
        for c in text.chars() {
            let g = face.glyph_index(c)?;
            let mut pen = Pen(PathBuilder::new());
            face.outline_glyph(g, &mut pen);
            if let Some(path) = pen.0.finish() { logo.fill_path(&path, &paint, FillRule::Winding, Transform::from_row(k, 0.0, 0.0, -k, x, y), None) }
            x += face.glyph_hor_advance(g)? as f32 * k;
        }
        x += side * GAP;
    }
    Some(logo)
}
/// Radius of its corners, smaller than the logo's elsewhere, as a part of its side.
#[cfg(not(target_arch = "wasm32"))]
const CORNER: f32 = 0.09;
/// Height of the name's letters and where it starts, as parts of the logo's side.
#[cfg(not(target_arch = "wasm32"))]
const NAME_SIZE: f32 = 0.046;
/// The version's letters, and the room before it.
#[cfg(not(target_arch = "wasm32"))]
const VERSION_SIZE: f32 = 0.034;
#[cfg(not(target_arch = "wasm32"))]
const GAP: f32 = 0.016;
#[cfg(not(target_arch = "wasm32"))]
const NAME_AT: [f32; 2] = [0.075, 0.925];

/// The loading screen's picture, as rows of premultiplied BGRA from the top.
#[cfg(any(not(any(target_arch = "wasm32", target_os = "macos")), test))]
fn picture(px: u32) -> Option<Vec<u8>> {
    Some(named(px)?.pixels().iter().flat_map(|p| [p.blue(), p.green(), p.red(), p.alpha()]).collect())
}

#[cfg(target_arch = "wasm32")]
pub fn place(_: &eframe::CreationContext) {}
#[cfg(target_arch = "wasm32")]
pub fn frame(_: &egui::Context, _: &eframe::Frame) {}
#[cfg(target_os = "macos")]
pub use mac::{frame, hook, place, show};
#[cfg(not(any(windows, target_os = "macos", target_arch = "wasm32")))]
pub use x11::{frame, place, show};
#[cfg(windows)]
pub use win::{frame, place, show};

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::{class, msg_send, AnyThread, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{NSBackingStoreType, NSColor, NSFloatingWindowLevel, NSImage, NSImageView, NSScreen, NSView, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSData, NSPoint, NSRect, NSSize, NSTimer};
    use std::cell::{Cell, RefCell};
    use std::ptr::NonNull;
    use std::time::{Duration, Instant};

    /// Side of the logo, in points.
    const SIDE: f64 = 270.0;
    /// A Mac is ready almost at once: the logo stays this long, or it would only flash.
    const LEAST: Duration = Duration::from_millis(800);
    /// Pictures of the interface before it is shown, and the longest wait for them.
    const PICTURES: u32 = 3;
    const PATIENCE: Duration = Duration::from_secs(2);

    #[derive(Default)]
    struct State { logo: RefCell<Option<Retained<NSWindow>>>, app: RefCell<Option<Retained<NSWindow>>>, since: Cell<Option<Instant>>, made: Cell<Option<Instant>>, frames: Cell<u32>, done: Cell<bool> }
    thread_local! { static S: State = State::default() }

    /// The window library must be the first to speak to the system: see `hook`.
    pub fn show() {}
    /// Just before the app's window is made: puts the logo up.
    pub fn hook(v: egui::ViewportBuilder) -> egui::ViewportBuilder {
        if let Some(mtm) = MainThreadMarker::new() { S.with(|s| { *s.logo.borrow_mut() = logo(mtm); s.since.set(Some(Instant::now())) }) }
        v
    }
    fn logo(mtm: MainThreadMarker) -> Option<Retained<NSWindow>> {
        let png = named(SIDE as u32 * 2)?.encode_png().ok()?;
        let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&png))?;
        let size = NSSize::new(SIDE, SIDE);
        image.setSize(size);
        let r = NSScreen::mainScreen(mtm)?.visibleFrame();
        let at = NSPoint::new(r.origin.x + (r.size.width - SIDE) / 2.0, r.origin.y + (r.size.height - SIDE) / 2.0);
        // SAFETY: a plain window; closed by its owner only.
        let w = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), NSRect::new(at, size), NSWindowStyleMask::Borderless, NSBackingStoreType::Buffered, false) };
        unsafe { w.setReleasedWhenClosed(false) };
        w.setOpaque(false);
        w.setBackgroundColor(Some(&NSColor::clearColor()));
        w.setHasShadow(false);
        w.setIgnoresMouseEvents(true);
        w.setLevel(NSFloatingWindowLevel);
        w.setContentView(Some(&NSImageView::imageViewWithImage(&image, mtm)));
        w.orderFrontRegardless();
        w.display();
        // On screen now: the graphics card keeps this thread busy next.
        // SAFETY: a class method without arguments.
        let _: () = unsafe { msg_send![class!(CATransaction), flush] };
        Some(w)
    }
    /// The app's window is made: out of sight until the interface is drawn.
    pub fn place(cc: &eframe::CreationContext) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(RawWindowHandle::AppKit(h)) = cc.window_handle().map(|h| h.as_raw()) else { return };
        // SAFETY: the window's view, alive while the window is, on the main thread.
        let Some(w) = unsafe { h.ns_view.cast::<NSView>().as_ref() }.window() else { return };
        if S.with(|s| s.logo.borrow().is_none()) { return }
        w.setAlphaValue(0.0);
        S.with(|s| { *s.app.borrow_mut() = Some(w); s.made.set(Some(Instant::now())) });
        // By the clock, not by the frames: whatever happens, the window shows.
        let tick = RcBlock::new(|t: NonNull<NSTimer>| {
            let over = S.with(|s| {
                let (up, made) = (s.since.get().map_or(LEAST, |t| t.elapsed()), s.made.get().map_or(PATIENCE, |t| t.elapsed()));
                if up < LEAST || s.frames.get() < PICTURES && made < PATIENCE { return false }
                if let Some(w) = s.app.borrow_mut().take() { w.setAlphaValue(1.0) }
                if let Some(l) = s.logo.borrow_mut().take() { l.orderOut(None) }
                s.done.set(true);
                true
            });
            // SAFETY: the timer is alive while it calls.
            if over { unsafe { t.as_ref() }.invalidate() }
        });
        // SAFETY: the block takes the timer, on the thread that made it.
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.03, true, &tick) };
    }
    pub fn frame(ctx: &egui::Context, _: &eframe::Frame) {
        S.with(|s| if !s.done.get() { s.frames.set(s.frames.get() + 1); ctx.request_repaint() })
    }
}

#[cfg(not(any(windows, target_os = "macos", target_arch = "wasm32")))]
mod x11 {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::time::{Duration, Instant};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::*;

    /// Side of the logo, in points.
    const SIDE: f32 = 270.0;
    /// Pictures of the interface before the logo leaves, and the longest it stays.
    const PICTURES: u32 = 3;
    const LONGEST: Duration = Duration::from_secs(20);
    static FRAMES: AtomicU32 = AtomicU32::new(0);
    static DONE: AtomicBool = AtomicBool::new(false);

    /// Put the logo up. Returns at once; without X11 the app simply starts without it.
    pub fn show() { let _ = std::thread::Builder::new().name("loading screen".into()).spawn(|| { let _ = logo(); }); }
    pub fn place(_: &eframe::CreationContext) {}
    pub fn frame(ctx: &egui::Context, _: &eframe::Frame) {
        if DONE.load(Ordering::Relaxed) { return }
        if FRAMES.fetch_add(1, Ordering::Relaxed) >= PICTURES { DONE.store(true, Ordering::Relaxed) } else { ctx.request_repaint() }
    }

    fn logo() -> Result<(), Box<dyn std::error::Error>> {
        let start = Instant::now();
        let (c, n) = x11rb::connect(None)?;
        let screen = &c.setup().roots[n];
        // See-through colours, and a desktop that shows them so: otherwise a black square would surround it.
        let depth = screen.allowed_depths.iter().find(|d| d.depth == 32).and_then(|d| d.visuals.iter().find(|v| v.class == VisualClass::TRUE_COLOR && v.red_mask == 0xff0000));
        let (Some(visual), manager) = (depth, c.intern_atom(false, format!("_NET_WM_CM_S{n}").as_bytes())?.reply()?.atom) else { return Ok(()) };
        if c.get_selection_owner(manager)?.reply()?.owner == x11rb::NONE { return Ok(()) }
        let dpi = x11rb::resource_manager::new_from_default(&c).ok().and_then(|d| d.get_value::<f32>("Xft.dpi", "").ok().flatten()).unwrap_or(96.0);
        // The main monitor, among several.
        let all = (0, 0, screen.width_in_pixels, screen.height_in_pixels);
        let at = main_monitor(&c, screen.root).unwrap_or(all);
        let side = ((SIDE * (dpi / 96.0).clamp(1.0, 4.0)) as u16).min(at.3 / 3).max(16);
        let Some(pixels) = picture(side as u32) else { return Ok(()) };
        let (win, map, gc) = (c.generate_id()?, c.generate_id()?, c.generate_id()?);
        c.create_colormap(ColormapAlloc::NONE, map, screen.root, visual.visual_id)?;
        // No frame, no place in the taskbar: the window manager leaves it alone.
        let look = CreateWindowAux::new().background_pixel(0).border_pixel(0).override_redirect(1).colormap(map).event_mask(EventMask::EXPOSURE);
        let (x, y) = (at.0 + (at.2 as i16 - side as i16) / 2, at.1 + (at.3 as i16 - side as i16) / 2);
        c.create_window(32, win, screen.root, x, y, side, side, 0, WindowClass::INPUT_OUTPUT, visual.visual_id, &look)?;
        c.create_gc(gc, win, &CreateGCAux::new())?;
        c.map_window(win)?;
        c.flush()?;
        while !DONE.load(Ordering::Relaxed) && start.elapsed() < LONGEST {
            while let Some(e) = c.poll_for_event()? {
                if !matches!(e, x11rb::protocol::Event::Expose(_)) { continue }
                // By strips: a request has a largest size.
                let (row, strip) = (side as usize * 4, 32usize);
                for (i, part) in pixels.chunks(row * strip).enumerate() { c.put_image(ImageFormat::Z_PIXMAP, win, gc, side, (part.len() / row) as u16, 0, (i * strip) as i16, 0, 32, part)?; }
                c.flush()?;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        c.destroy_window(win)?;
        c.flush()?;
        Ok(())
    }
    fn main_monitor(c: &impl Connection, root: Window) -> Option<(i16, i16, u16, u16)> {
        use x11rb::protocol::randr::ConnectionExt as _;
        let l = c.randr_get_monitors(root, true).ok()?.reply().ok()?.monitors;
        l.iter().find(|m| m.primary).or(l.first()).map(|m| (m.x, m.y, m.width, m.height))
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{BOOL, HWND, POINT, RECT, SIZE};
    use windows_sys::Win32::Graphics::Dwm::{DwmFlush, DwmSetWindowAttribute, DWMWA_CLOAK, DWMWA_TRANSITIONS_FORCEDISABLED};
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    /// Whatever happens, the logo leaves and the window shows after this long.
    const LONGEST: Duration = Duration::from_secs(20);
    /// Side of the logo, in points.
    const SIDE: i32 = 270;

    static FRAMES: AtomicU32 = AtomicU32::new(0);
    /// Whole pictures in a row.
    static WHOLE: AtomicU32 = AtomicU32::new(0);
    /// The logo's window, while it is there.
    static LOGO: AtomicIsize = AtomicIsize::new(0);
    static DONE: AtomicBool = AtomicBool::new(false);
    /// The app's window while it is out of sight.
    static HIDDEN: AtomicIsize = AtomicIsize::new(0);

    unsafe fn attribute(w: HWND, which: i32, on: bool) {
        let v = on as BOOL;
        DwmSetWindowAttribute(w, which as u32, (&v as *const BOOL).cast(), std::mem::size_of::<BOOL>() as u32);
    }

    /// Put the logo up. Returns at once.
    pub fn show() {
        // The same choice winit makes a moment later: it has to come before the first window.
        // SAFETY: a plain call, without pointers of ours.
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        // Without a thread the app simply starts without its loading screen.
        // SAFETY: the window is created, used and destroyed on that thread.
        let _ = std::thread::Builder::new().name("loading screen".into()).spawn(|| unsafe { logo() });
    }

    /// Put the app's window in its place, out of sight until the interface is drawn.
    pub fn place(cc: &eframe::CreationContext) {
        let Some(w) = crate::place::handle(cc) else { return };
        // SAFETY: plain calls on this process's own window.
        unsafe { attribute(w, DWMWA_CLOAK, true); attribute(w, DWMWA_TRANSITIONS_FORCEDISABLED, true) }
        HIDDEN.store(w as isize, Ordering::SeqCst);
        crate::place::open(w);
    }

    /// Called at the start of every frame of the app: shows its window once it is finished.
    pub fn frame(ctx: &egui::Context, frame: &eframe::Frame) {
        if DONE.load(Ordering::Relaxed) { return }
        let n = FRAMES.fetch_add(1, Ordering::Relaxed);
        let mut r: RECT = unsafe { std::mem::zeroed() };
        let Some(w) = crate::place::handle(frame) else { return };
        // SAFETY: a structure of ours, filled in by the call.
        unsafe { GetClientRect(w, &mut r) };
        let window = [r.right as u32, r.bottom as u32];
        let drawn = ctx.screen_rect().size() * ctx.pixels_per_point();
        // Only the graphics card's renderer says what reached the screen.
        let shown = if frame.wgpu_render_state().is_some() { eframe::egui_wgpu::winit::presented() } else { Some(window) };
        let run = whole(WHOLE.load(Ordering::Relaxed), drawn.into(), shown, window);
        WHOLE.store(run, Ordering::Relaxed);
        if run >= ENOUGH || n >= AT_MOST { reveal() } else { ctx.request_repaint() }
    }

    fn reveal() {
        let w = HIDDEN.swap(0, Ordering::SeqCst) as HWND;
        if !w.is_null() {
            // SAFETY: plain calls on this process's own window.
            unsafe {
                // Until the last picture is the one Windows has in hand.
                DwmFlush();
                DwmFlush();
                attribute(w, DWMWA_CLOAK, false);
                let logo = LOGO.swap(0, Ordering::SeqCst) as HWND;
                if !logo.is_null() { ShowWindow(logo, SW_HIDE); }
                SetForegroundWindow(w);
                attribute(w, DWMWA_TRANSITIONS_FORCEDISABLED, false)
            }
        }
        DONE.store(true, Ordering::SeqCst);
    }

    unsafe fn logo() {
        let start = Instant::now();
        // In the middle of the screen the window opens on, wherever the window is on it.
        let Some(at) = crate::place::opening().map(|(_, screen)| crate::place::monitor(screen)) else { return };
        let side = (SIDE * crate::place::scale(at) / 96).min((at[3] - at[1]) / 3).max(16);
        let Some(pixels) = picture(side as u32) else { return };
        let class: Vec<u16> = "AniNimLoading\0".encode_utf16().collect();
        let module = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            style: 0, lpfnWndProc: Some(DefWindowProcW), cbClsExtra: 0, cbWndExtra: 0, hInstance: module, hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_APPSTARTING), hbrBackground: null_mut(), lpszMenuName: null(), lpszClassName: class.as_ptr(),
        };
        if RegisterClassW(&wc) == 0 { return }
        // No button in the taskbar, no focus, and clicks go through it.
        let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        let w = CreateWindowExW(ex, class.as_ptr(), null(), WS_POPUP, 0, 0, side, side, null_mut(), null_mut(), module, null());
        if w.is_null() { return }
        let to = POINT { x: (at[0] + at[2] - side) / 2, y: (at[1] + at[3] - side) / 2 };
        if draw(w, &pixels, side, to) { ShowWindow(w, SW_SHOWNOACTIVATE); LOGO.store(w as isize, Ordering::SeqCst) }
        SetTimer(w, 1, 10, None);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&m);
            if start.elapsed() > LONGEST { reveal() }
            if DONE.load(Ordering::SeqCst) { break }
        }
        LOGO.store(0, Ordering::SeqCst);
        DestroyWindow(w);
    }

    /// Give the window its picture, transparent where the logo is not.
    unsafe fn draw(w: HWND, pixels: &[u8], side: i32, to: POINT) -> bool {
        let mut i: BITMAPINFO = std::mem::zeroed();
        // A negative height: rows from the top.
        i.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: side, biHeight: -side, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
        let dc = CreateCompatibleDC(null_mut());
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &i, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mut done = false;
        if !bitmap.is_null() && !bits.is_null() && pixels.len() == (side * side * 4) as usize {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u8>(), pixels.len());
            let old = SelectObject(dc, bitmap);
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            done = UpdateLayeredWindow(w, null_mut(), &to, &SIZE { cx: side, cy: side }, dc, &POINT { x: 0, y: 0 }, 0, &blend, ULW_ALPHA) != 0;
            SelectObject(dc, old);
        }
        DeleteObject(bitmap);
        DeleteDC(dc);
        done
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_loading_screen_is_the_logo_and_nothing_around_it() {
        let px = 540;
        let p = super::picture(px).unwrap();
        assert_eq!(p.len(), (px * px * 4) as usize);
        let at = |x: u32, y: u32| { let i = ((y * px + x) * 4) as usize; [p[i], p[i + 1], p[i + 2], p[i + 3]] };
        assert_eq!(at(0, 0), [0; 4], "transparent beside the rounded corner");
        // The tile of the logo, in blue, green, red: rgb(50, 83, 94).
        assert_eq!(at(px / 2, px / 16), [94, 83, 50, 255]);
        // Nothing of the logo is white in its bottom left corner: that is the name.
        let white = |x: std::ops::Range<u32>| (px * 84 / 100..px * 93 / 100).any(|y| x.clone().any(|x| at(x, y) == [255; 4]));
        assert!(white(px * 7 / 100..px * 23 / 100) && !white(px * 25 / 100..px));
        // The version beside it, dimmer than the name, and nothing further.
        let grey = |x: std::ops::Range<u32>| (px * 84 / 100..px * 93 / 100).any(|y| x.clone().any(|x| at(x, y)[2] > 160));
        assert!(grey(px * 25 / 100..px * 38 / 100) && !grey(px * 42 / 100..px * 60 / 100));
        if let Ok(f) = std::env::var("ANINIM_LOADING") { super::named(270).unwrap().save_png(f).unwrap() }
        assert!(p.chunks(4).all(|c| c[..3].iter().all(|v| *v <= c[3])), "premultiplied");
    }
    #[test]
    fn the_window_waits_for_whole_pictures() {
        let window = [2560, 1369];
        let (small, full) = ([1982.0, 1140.0], [2560.0, 1369.0]);
        assert_eq!(super::whole(0, full, Some(window), window), 1);
        assert_eq!(super::whole(2, full, Some(window), window), super::ENOUGH);
        // Laid out for the whole window, but drawn on a surface of the former size.
        assert_eq!(super::whole(2, full, Some([1982, 1140]), window), 0);
        assert_eq!(super::whole(2, small, Some(window), window), 0);
        assert_eq!(super::whole(2, full, None, window), 0, "a frame that never reached the screen");
    }
}

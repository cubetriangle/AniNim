//! Pen pressure from tablets whose driver does not go through Windows Ink, and the tilt of any pen.
//!
//! With Windows Ink on, the pen arrives as pointer messages that winit turns into touch events
//! with a force, and the canvas reads that. Many Wacom, Huion and XP-Pen setups turn Windows Ink
//! off: the pen then only moves the mouse, and its pressure is only told through Wintab.
//! `wintab32.dll` is installed by those drivers; it is loaded at run time, so nothing is needed
//! when it is missing. A context is opened on the app's window and its packets are read once
//! per frame: the pressure, and the tilt of the pens that have it.
//!
//! winit passes the pressure of Windows Ink on but not the tilt: it is read from the same messages
//! as they reach the window (see `dpi::calm_moves`).

use eframe::egui::{self, Event};
use std::sync::Mutex;

/// How far a pen leans, in degrees from upright, towards the right and the bottom of the screen.
pub type Lean = [f32; 2];
/// What the last pen message said since it was last asked: a lean, or a pen that gives none.
static INK: Mutex<Option<Option<Lean>>> = Mutex::new(None);
/// The tilt told by Windows Ink since the last call; None when no pen moved.
pub fn ink() -> Option<Option<Lean>> { INK.lock().unwrap_or_else(|e| e.into_inner()).take() }
/// Windows, Macs and Linux give the angles of the pen seen from the front and from the side.
fn from_sides(x: f32, y: f32) -> Lean {
    let (x, y) = (x.clamp(-89.0, 89.0).to_radians().tan(), y.clamp(-89.0, 89.0).to_radians().tan());
    let l = x.hypot(y);
    if l < 1e-4 { return [0.0; 2] }
    let k = l.atan().to_degrees() / l;
    [x * k, y * k]
}
/// Wintab gives the direction, clockwise from the top of the tablet, and the height above it.
fn from_above(azimuth: f32, altitude: f32) -> Lean {
    let (a, l) = (azimuth.to_radians(), (90.0 - altitude.abs()).clamp(0.0, 90.0));
    [a.sin() * l, -a.cos() * l]
}
/// Mac and Linux: the pen moves the mouse there too, and each of its moves is told here apart, by
/// `mac_window` and `linux_pen`: whatever the maker, as it is the system that is asked.
#[cfg(any(target_os = "macos", target_os = "linux", test))]
pub mod pen {
    use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, Mutex};
    use std::time::{Duration, Instant};
    static TOLD: Mutex<(Vec<f32>, Option<Instant>)> = Mutex::new((vec![], None));
    static FOUND: AtomicBool = AtomicBool::new(false);
    static ON: AtomicBool = AtomicBool::new(true);
    /// A move, a press or a lift of a pen: its pressure, 0 in the air, and how it leans to the right
    /// and to the bottom, in degrees, if it says so.
    pub fn tell(pressure: f32, lean: Option<(f32, f32)>) {
        if !ON.load(Relaxed) || !pressure.is_finite() { return }
        FOUND.store(true, Relaxed);
        *super::INK.lock().unwrap_or_else(|e| e.into_inner()) = Some(lean.map(|(x, y)| super::from_sides(x, y)));
        let mut t = TOLD.lock().unwrap_or_else(|e| e.into_inner());
        // No frame reads them while the window is hidden.
        if t.0.len() >= 4096 { t.0.clear() }
        t.0.push(pressure.clamp(0.0, 1.0));
        t.1 = Some(Instant::now());
    }
    pub fn found() -> bool { FOUND.load(Relaxed) }
    pub fn on() -> bool { ON.load(Relaxed) }
    pub fn turn_on(on: bool) { ON.store(on, Relaxed) }
    pub fn take() -> Vec<f32> {
        // On X11 the pressure comes by another way than the moves, a hair later at times: a pen in
        // use is waited for, or the first touch of a stroke would be as strong as a mouse's.
        for _ in 0..4 {
            let t = TOLD.lock().unwrap_or_else(|e| e.into_inner());
            if cfg!(not(target_os = "linux")) || !t.0.is_empty() || !t.1.is_some_and(|t| t.elapsed() < Duration::from_millis(300)) { break }
            drop(t);
            std::thread::sleep(Duration::from_micros(400));
        }
        std::mem::take(&mut TOLD.lock().unwrap_or_else(|e| e.into_inner()).0)
    }
}
/// The pointers that are fingers on a touch screen, by their number in Windows.
#[cfg(windows)]
static FINGERS: Mutex<Vec<u64>> = Mutex::new(vec![]);
#[cfg(windows)]
pub fn is_finger(id: u64) -> bool { FINGERS.lock().unwrap_or_else(|e| e.into_inner()).contains(&id) }
/// A pointer message of the window: keep whether it is a finger, and the tilt when it comes from a pen.
#[cfg(windows)]
pub fn message(wparam: usize) {
    use windows_sys::Win32::UI::Input::Pointer::{GetPointerPenInfo, GetPointerType, POINTER_PEN_INFO};
    const TOUCH: i32 = 2;
    let id = (wparam & 0xffff) as u64;
    let mut kind = 0;
    // SAFETY: the kind is only filled by the call.
    let finger = unsafe { GetPointerType(id as u32, &mut kind) } != 0 && kind == TOUCH;
    {
        // Numbers are used again: a pen may come with that of an earlier finger.
        let mut l = FINGERS.lock().unwrap_or_else(|e| e.into_inner());
        if !finger { l.retain(|i| *i != id) } else if !l.contains(&id) { if l.len() > 40 { l.remove(0); } l.push(id) }
    }
    const TILT: u32 = 4 | 8;
    // SAFETY: the structure is only filled by the call, which fails for anything but a pen.
    let i = unsafe { let mut i: POINTER_PEN_INFO = std::mem::zeroed(); if GetPointerPenInfo((wparam & 0xffff) as u32, &mut i) == 0 { return } i };
    let t = (i.penMask & TILT != 0).then(|| from_sides(i.tiltX as f32, i.tiltY as f32));
    *INK.lock().unwrap_or_else(|e| e.into_inner()) = Some(t);
}

/// Ends each stroke at its lift. Everything the window received since the last frame comes at once:
/// after a quick stroke, the release and the pen already flying away above the tablet, or even the
/// next stroke. Taken together, the flight would be drawn as the end of the stroke. So a frame
/// stops at the release of the main button, and what came after it waits for the next frame.
/// A stroke that both starts and ends since the last frame takes two.
#[derive(Default)]
pub struct Lifts { later: Vec<Event> }
impl Lifts {
    pub fn hook(&mut self, raw: &mut egui::RawInput) {
        let mut all = std::mem::take(&mut self.later);
        all.append(&mut raw.events);
        let main = |e: &Event, down: bool| matches!(e, Event::PointerButton { button: egui::PointerButton::Primary, pressed, .. } if *pressed == down);
        if let Some(up) = all.iter().position(|e| main(e, false)) {
            if all[..up].iter().any(|e| main(e, true)) {
                // Pressed and released since the last frame: the stroke has to be seen started
                // before it ends, or it would not be drawn at all.
                self.later = all.split_off(up);
            } else if all[up + 1..].iter().any(|e| matches!(e, Event::PointerMoved(_) | Event::PointerButton { .. } | Event::PointerGone)) {
                // The pointer leaving, too: what is dropped lands where it still is.
                self.later = all.split_off(up + 1);
            }
        }
        raw.events = all;
    }
    /// Something waits for the next frame.
    pub fn waiting(&self) -> bool { !self.later.is_empty() }
    /// Pointer moves that wait.
    pub fn moves(&self) -> usize { self.later.iter().filter(|e| matches!(e, Event::PointerMoved(_))).count() }
}

/// Pressures read since the last poll, oldest first, 0..1 (0: the pen is not touching).
#[derive(Default)]
pub struct Tablet {
    #[cfg(windows)]
    imp: Option<win::Wintab>,
    tried: bool,
}

impl Tablet {
    /// Open the tablet on this window the first time, or close it when `on` is false.
    pub fn follow(&mut self, on: bool, frame: &eframe::Frame) {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        pen::turn_on(on);
        if !on {
            #[cfg(windows)]
            { self.imp = None }
            self.tried = false;
            return;
        }
        if self.tried { return }
        self.tried = true;
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = frame.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() { self.imp = win::Wintab::open(w.hwnd.get()) }
            }
        }
        #[cfg(not(windows))]
        let _ = frame;
    }
    /// A tablet answers.
    pub fn open(&self) -> bool {
        #[cfg(windows)]
        { self.imp.is_some() }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        { pen::found() }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        { false }
    }
    /// The tilt read by the last poll, from a tablet that has it.
    pub fn lean(&mut self) -> Option<Lean> {
        #[cfg(windows)]
        { self.imp.as_mut().and_then(|t| t.lean.take()) }
        #[cfg(not(windows))]
        { None }
    }
    pub fn poll(&mut self) -> Vec<f32> {
        #[cfg(windows)]
        if let Some(t) = &mut self.imp { return t.poll() }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        return pen::take();
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        vec![]
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(name: *const u16) -> isize;
        fn GetProcAddress(lib: isize, name: *const u8) -> *const c_void;
    }
    type Info = unsafe extern "system" fn(u32, u32, *mut c_void) -> u32;
    type Open = unsafe extern "system" fn(isize, *mut c_void, i32) -> isize;
    type Close = unsafe extern "system" fn(isize) -> i32;
    type Packets = unsafe extern "system" fn(isize, i32, *mut c_void) -> i32;
    type QueueSize = unsafe extern "system" fn(isize, i32) -> i32;

    const WTI_DEFSYSCTX: u32 = 4;
    const WTI_DEVICES: u32 = 100;
    const DVC_NPRESSURE: u32 = 15;
    const DVC_ORIENTATION: u32 = 17;
    const PK_BUTTONS: u32 = 0x40;
    const PK_X: u32 = 0x80;
    const PK_Y: u32 = 0x100;
    const PK_NORMAL_PRESSURE: u32 = 0x400;
    const PK_ORIENTATION: u32 = 0x1000;
    // Offsets in LOGCONTEXTW (212 bytes): 40 UTF-16 name units, then 32-bit fields.
    const LC_OPTIONS: usize = 80;
    const LC_PKTDATA: usize = 104;
    const LC_PKTMODE: usize = 108;
    const LC_MOVEMASK: usize = 112;
    const CXO_SYSTEM: u32 = 1;
    const CXO_MESSAGES: u32 = 4;

    /// Fields of 32 bits in a packet, in the order of their bits: buttons, pressure, then azimuth,
    /// altitude and twist when the pen has a tilt.
    const SHORT: usize = 2;
    const LONG: usize = 5;

    pub struct Wintab { ctx: isize, close: Close, packets: Packets, max: f32,
        /// Units of azimuth and altitude in one degree, for a pen that has a tilt.
        turn: Option<[f32; 2]>, pub lean: Option<super::Lean> }

    impl Wintab {
        pub fn open(hwnd: isize) -> Option<Wintab> {
            let name: Vec<u16> = "wintab32.dll".encode_utf16().chain([0]).collect();
            let lib = unsafe { LoadLibraryW(name.as_ptr()) };
            if lib == 0 { return None }
            let get = |n: &[u8]| { let p = unsafe { GetProcAddress(lib, n.as_ptr()) }; (!p.is_null()).then_some(p) };
            let (info, open, close, packets, queue) = (get(b"WTInfoW\0")?, get(b"WTOpenW\0")?, get(b"WTClose\0")?, get(b"WTPacketsGet\0")?, get(b"WTQueueSizeSet\0")?);
            // SAFETY: the signatures are those of the Wintab specification.
            let (info, open, close, packets, queue): (Info, Open, Close, Packets, QueueSize) = unsafe {
                (std::mem::transmute(info), std::mem::transmute(open), std::mem::transmute(close), std::mem::transmute(packets), std::mem::transmute(queue))
            };
            // No tablet service: nothing to open.
            if unsafe { info(0, 0, std::ptr::null_mut()) } == 0 { return None }
            // Pressure range of the device: LONG min, LONG max, UINT units, FIX32 resolution.
            let mut axis = [0i32; 4];
            let max = if unsafe { info(WTI_DEVICES, DVC_NPRESSURE, axis.as_mut_ptr().cast()) } > 0 && axis[1] > 0 { axis[1] as f32 } else { 1023.0 };
            // Azimuth, altitude and twist, each as above: their resolution is in units per turn.
            let mut o = [0i32; 12];
            let turn = (unsafe { info(WTI_DEVICES, DVC_ORIENTATION, o.as_mut_ptr().cast()) } > 0 && o[3] > 0 && o[7] > 0)
                .then(|| [o[3], o[7]].map(|r| (r as f32 / 65536.0 / 360.0).max(1e-3)));
            // The system context as the driver describes it, asking only for buttons, pressure and tilt,
            // read by polling (no messages to the window) and moving the cursor as usual.
            let mut lc = [0u32; 64];
            if unsafe { info(WTI_DEFSYSCTX, 0, lc.as_mut_ptr().cast()) } == 0 { return None }
            let set = |lc: &mut [u32; 64], at: usize, v: u32| lc[at / 4] = v;
            let options = (lc[LC_OPTIONS / 4] | CXO_SYSTEM) & !CXO_MESSAGES;
            set(&mut lc, LC_OPTIONS, options);
            set(&mut lc, LC_PKTDATA, PK_BUTTONS | PK_NORMAL_PRESSURE | if turn.is_some() { PK_ORIENTATION } else { 0 });
            set(&mut lc, LC_PKTMODE, 0);
            set(&mut lc, LC_MOVEMASK, PK_BUTTONS | PK_NORMAL_PRESSURE | PK_X | PK_Y);
            let ctx = unsafe { open(hwnd, lc.as_mut_ptr().cast(), 1) };
            if ctx == 0 { return None }
            unsafe { queue(ctx, 128) };
            Some(Wintab { ctx, close, packets, max, turn, lean: None })
        }
        pub fn poll(&mut self) -> Vec<f32> {
            let mut out = vec![];
            const MOST: usize = 64;
            let mut buf = [0u32; MOST * LONG];
            let size = if self.turn.is_some() { LONG } else { SHORT };
            // Drain the queue; a stalled queue must not keep the loop going.
            for _ in 0..16 {
                let n = unsafe { (self.packets)(self.ctx, MOST as i32, buf.as_mut_ptr().cast()) }.clamp(0, MOST as i32) as usize;
                out.extend(buf[..n * size].chunks(size).map(|p| (p[1] as f32 / self.max).clamp(0.0, 1.0)));
                if let (Some([a, h]), Some(p)) = (self.turn, buf[..n * size].chunks(size).last()) { self.lean = Some(super::from_above(p[2] as i32 as f32 / a, p[3] as i32 as f32 / h)) }
                if n < MOST { break }
            }
            out
        }
    }
    impl Drop for Wintab {
        fn drop(&mut self) { unsafe { (self.close)(self.ctx) }; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_ways_of_telling_the_tilt_agree() {
        let near = |a: Lean, b: Lean| assert!((a[0] - b[0]).abs() < 0.1 && (a[1] - b[1]).abs() < 0.1, "{a:?} {b:?}");
        near(from_sides(0.0, 0.0), [0.0, 0.0]);
        near(from_above(0.0, 90.0), [0.0, 0.0]);
        // Leaning 40 degrees to the right, then towards the hand.
        near(from_sides(40.0, 0.0), [40.0, 0.0]);
        near(from_above(90.0, 50.0), [40.0, 0.0]);
        near(from_sides(0.0, 40.0), from_above(180.0, 50.0));
        // Between the two: the same direction, more lean than each side shows.
        let d = from_sides(30.0, 30.0);
        assert!(d[0] == d[1] && d[0].hypot(d[1]) > 39.0 && d[0].hypot(d[1]) < 40.0, "{d:?}");
    }
}

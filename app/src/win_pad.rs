//! Windows: where each finger is on a precision trackpad, read from its reports (raw input). The
//! system itself only tells a wheel, so a turn would be lost.
use crate::trackpad::{bin, Fingers};
use eframe::egui::{pos2, Pos2};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};
use windows_sys::Win32::Devices::HumanInterfaceDevice::*;
use windows_sys::Win32::Foundation::{HANDLE, HWND};
use windows_sys::Win32::UI::Input::*;

const DIGITIZER: u16 = 0x0D;
const TOUCH_PAD: u16 = 0x05;
const TIP: u16 = 0x42;
const CONTACT: u16 = 0x51;
const COUNT: u16 = 0x54;
const DESKTOP: u16 = 0x01;
/// A finger that crosses the whole width of the trackpad moves the view by this, in points.
const WIDTH: f32 = 900.0;

/// One finger's place in the reports.
struct Slot { link: u16, /** Their least values. */ x: i32, y: i32, /** Points by unit. */ by: (f32, f32) }
struct Pad { device: HANDLE, /** Aligned as the system wants it. */ data: Vec<u64>, slots: Vec<Slot> }
#[derive(Default)]
struct State { pads: Vec<Pad>, fingers: Fingers, /** The fingers of a frame told in several reports, and how many it has. */ part: Vec<(u32, Pos2, bool)>, of: usize }
thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static SEEN: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Two fingers were read just now: the pinch the system makes of them is not needed.
pub fn reads() -> bool { SEEN.get().is_some_and(|t| t.elapsed() < Duration::from_millis(800)) }

pub fn start(hwnd: HWND) {
    let d = RAWINPUTDEVICE { usUsagePage: DIGITIZER, usUsage: TOUCH_PAD, dwFlags: 0, hwndTarget: hwnd };
    // SAFETY: one description, of the size told. Without a trackpad, nothing comes.
    unsafe { RegisterRawInputDevices(&d, 1, size_of::<RAWINPUTDEVICE>() as u32); }
}

/// A WM_INPUT message.
pub fn message(lparam: isize) {
    if !bin::on() { return }
    let head = size_of::<RAWINPUTHEADER>();
    let mut size = 0u32;
    // SAFETY: asked for its size first, then written into a buffer of that size, aligned.
    let buf = unsafe {
        if GetRawInputData(lparam as HRAWINPUT, RID_INPUT, std::ptr::null_mut(), &mut size, head as u32) != 0 || (size as usize) < head + 8 { return }
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        if GetRawInputData(lparam as HRAWINPUT, RID_INPUT, buf.as_mut_ptr().cast(), &mut size, head as u32) != size { return }
        buf
    };
    // SAFETY: `buf` holds at least the header and the two sizes, all plain numbers.
    let (h, each, count) = unsafe {
        let p = buf.as_ptr().cast::<u8>();
        (p.cast::<RAWINPUTHEADER>().read(), p.add(head).cast::<u32>().read() as usize, p.add(head + 4).cast::<u32>().read() as usize)
    };
    if h.dwType != RIM_TYPEHID || each == 0 { return }
    // SAFETY: the bytes of `buf`, which outlives them.
    let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), size as usize) };
    STATE.with_borrow_mut(|s| {
        if !s.pads.iter().any(|p| p.device == h.hDevice) { s.pads.push(Pad::open(h.hDevice)) }
        for r in bytes[head + 8..].chunks_exact(each).take(count) { s.report(h.hDevice, r) }
    })
}

impl Pad {
    /// A device that can't be read has no slot.
    fn open(device: HANDLE) -> Pad {
        let mut pad = Pad { device, data: vec![], slots: vec![] };
        let mut size = 0u32;
        // SAFETY: each call is given the room it is told of.
        unsafe {
            GetRawInputDeviceInfoW(device, RIDI_PREPARSEDDATA, std::ptr::null_mut(), &mut size);
            if size == 0 { return pad }
            pad.data = vec![0u64; (size as usize).div_ceil(8)];
            if GetRawInputDeviceInfoW(device, RIDI_PREPARSEDDATA, pad.data.as_mut_ptr().cast(), &mut size) == u32::MAX { return pad }
            let mut caps: HIDP_CAPS = std::mem::zeroed();
            if HidP_GetCaps(pad.data(), &mut caps) != HIDP_STATUS_SUCCESS { return pad }
            let mut n = caps.NumberInputValueCaps;
            let mut values: Vec<HIDP_VALUE_CAPS> = vec![std::mem::zeroed(); n as usize];
            if n == 0 || HidP_GetValueCaps(HidP_Input, values.as_mut_ptr(), &mut n, pad.data()) != HIDP_STATUS_SUCCESS { return pad }
            values.truncate(n as usize);
            let of = |link: u16, page: u16, usage: u16| values.iter().find(|v| v.LinkCollection == link && v.UsagePage == page && v.IsRange == 0 && v.Anonymous.NotRange.Usage == usage);
            for id in values.iter().filter(|v| v.UsagePage == DIGITIZER && v.IsRange == 0 && v.Anonymous.NotRange.Usage == CONTACT) {
                let link = id.LinkCollection;
                let (Some(x), Some(y)) = (of(link, DESKTOP, 0x30), of(link, DESKTOP, 0x31)) else { continue };
                // Its real size, or its own units where that is not told.
                let real = |v: &HIDP_VALUE_CAPS| (v.PhysicalMax - v.PhysicalMin) as f32;
                let wide = |v: &HIDP_VALUE_CAPS| (v.LogicalMax - v.LogicalMin) as f32;
                if wide(x) <= 0.0 || wide(y) <= 0.0 { continue }
                let tall = if real(x) > 0.0 && real(y) > 0.0 && x.UnitsExp == y.UnitsExp { real(y) / real(x) } else { wide(y) / wide(x) };
                pad.slots.push(Slot { link, x: x.LogicalMin, y: y.LogicalMin, by: (WIDTH / wide(x), WIDTH * tall / wide(y)) });
            }
        }
        pad
    }
    fn data(&self) -> PHIDP_PREPARSED_DATA { self.data.as_ptr() as PHIDP_PREPARSED_DATA }
    fn value(&self, link: u16, page: u16, usage: u16, report: &[u8]) -> Option<u32> {
        let mut v = 0;
        // SAFETY: the report is as long as told.
        (unsafe { HidP_GetUsageValue(HidP_Input, page, link, usage, &mut v, self.data(), report.as_ptr(), report.len() as u32) } == HIDP_STATUS_SUCCESS).then_some(v)
    }
    fn touches(&self, link: u16, report: &[u8]) -> bool {
        let (mut on, mut n) = ([0u16; 16], 16u32);
        let mut report = report.to_vec();
        // SAFETY: room for 16 buttons, told; the report is a copy of the same length.
        let ok = unsafe { HidP_GetUsages(HidP_Input, DIGITIZER, link, on.as_mut_ptr(), &mut n, self.data(), report.as_mut_ptr(), report.len() as u32) } == HIDP_STATUS_SUCCESS;
        ok && on[..(n as usize).min(16)].contains(&TIP)
    }
}

impl State {
    fn report(&mut self, device: HANDLE, r: &[u8]) {
        let Some(pad) = self.pads.iter().find(|p| p.device == device) else { return };
        if pad.slots.is_empty() { return }
        // Zero: more fingers of the frame before.
        match pad.value(0, DIGITIZER, COUNT, r) {
            Some(0) if !self.part.is_empty() => {}
            Some(n) => { self.part.clear(); self.of = n as usize }
            None => return,
        }
        for s in pad.slots.iter().take(self.of.saturating_sub(self.part.len())) {
            let (Some(id), Some(x), Some(y)) = (pad.value(s.link, DIGITIZER, CONTACT, r), pad.value(s.link, DESKTOP, 0x30, r), pad.value(s.link, DESKTOP, 0x31, r)) else { continue };
            let at = pos2((x as i32 - s.x) as f32 * s.by.0, (y as i32 - s.y) as f32 * s.by.1);
            self.part.push((id, at, pad.touches(s.link, r)));
        }
        if self.part.len() < self.of { return }
        let touching: Vec<(u32, Pos2)> = self.part.drain(..).filter(|f| f.2).map(|f| (f.0, f.1)).collect();
        self.of = 0;
        if touching.len() == 2 { SEEN.set(Some(Instant::now())) }
        if let Some(t) = self.fingers.frame(&touching) { bin::put(t) }
    }
}

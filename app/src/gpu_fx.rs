//! Effects worked out on the graphics card: the filters of `node_fx` that gain from it, as
//! compute shaders (`fx.wgsl`), each doing what its CPU version does step for step. A picture
//! goes up, through one or more passes, and comes back; anything the card cannot do (no card,
//! too large a picture, an error) falls back to the CPU, which always gives the picture.
use crate::node_fx::Kind;
use eframe::wgpu;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tiny_skia::Pixmap;
use wgpu::util::DeviceExt;

pub struct Gpu {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    module: wgpu::ShaderModule,
    group: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    pipes: Mutex<HashMap<&'static str, Arc<wgpu::ComputePipeline>>>,
    /// Pipelines of addon effects, by the hash of their code.
    addons: Mutex<HashMap<u64, Arc<wgpu::ComputePipeline>>>,
    /// Bound where a pass reads nothing.
    dummy: wgpu::Buffer,
    /// The largest buffer a pass may use.
    max: u64,
    /// One picture on the card at a time: passes from several threads would mix their
    /// error reports.
    busy: Mutex<()>,
    /// Gone wrong once: the CPU from then on.
    broken: AtomicBool,
}

static GPU: OnceLock<Gpu> = OnceLock::new();
static ON: AtomicBool = AtomicBool::new(true);

/// The app's card, once the window has one (not in the fallback renderer).
pub fn install(device: Arc<wgpu::Device>, queue: Arc<wgpu::Queue>) {
    if GPU.get().is_some() { return }
    if let Some(g) = Gpu::new(device, queue) { let _ = GPU.set(g); }
}
/// Effects on the card (true) or the CPU, as set in the preferences.
pub fn set_enabled(on: bool) { ON.store(on, Ordering::Relaxed) }
/// The card can work effects out.
pub fn available() -> bool { GPU.get().is_some_and(|g| !g.broken.load(Ordering::Relaxed)) }
/// There is a card, whether or not the app's own effects are set to it.
pub fn card() -> bool { for_addons().is_some() }
/// The card for addon effects: they run nowhere else, so whatever the preferences say.
#[cfg(not(test))]
pub fn for_addons() -> Option<&'static Gpu> { GPU.get().filter(|g| !g.broken.load(Ordering::Relaxed)) }
#[cfg(test)]
pub fn for_addons() -> Option<&'static Gpu> { for_tests() }
/// The card to work effects out on, if it is on.
pub fn active() -> Option<&'static Gpu> {
    if !ON.load(Ordering::Relaxed) { return None }
    GPU.get().filter(|g| !g.broken.load(Ordering::Relaxed))
}

/// Waits for a future that the native backend completes at once or after a `poll`.
fn block_on<F: std::future::Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    let waker = std::task::Waker::noop();
    let mut cx = std::task::Context::from_waker(waker);
    loop {
        if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) { return v }
        std::thread::yield_now();
    }
}

/// What a pass is told: output size, input size, twelve numbers, four integers.
#[derive(Clone, Copy, Default)]
struct Prm { w: u32, h: u32, bw: u32, bh: u32, v: [f32; 12], i: [i32; 4] }
impl Prm {
    fn new(w: u32, h: u32) -> Self { Prm { w, h, bw: w, bh: h, ..Default::default() } }
    fn bytes(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(80);
        for x in [self.w, self.h, self.bw, self.bh] { b.extend(x.to_le_bytes()) }
        for x in self.v { b.extend(x.to_le_bytes()) }
        for x in self.i { b.extend(x.to_le_bytes()) }
        b
    }
}

/// Passes recorded for one picture, run together.
struct Run<'g> { g: &'g Gpu, enc: wgpu::CommandEncoder, bufs: Vec<(wgpu::Buffer, u32, u32)>, keep: Vec<wgpu::Buffer> }
type Id = usize;
impl Run<'_> {
    fn size(&self, id: Id) -> (u32, u32) { (self.bufs[id].1, self.bufs[id].2) }
    fn upload(&mut self, p: &Pixmap) -> Id {
        let b = self.g.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("fx in"), contents: p.data(), usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC });
        self.bufs.push((b, p.width(), p.height()));
        self.bufs.len() - 1
    }
    /// A new picture of `w` × `h`, `words` u32 per pixel.
    fn image(&mut self, w: u32, h: u32, words: u64) -> Id {
        let size = (w as u64 * h as u64 * words * 4).max(16);
        let b = self.g.device.create_buffer(&wgpu::BufferDescriptor { label: Some("fx"), size, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
        self.bufs.push((b, w, h));
        self.bufs.len() - 1
    }
    fn pass(&mut self, entry: &'static str, ins: [Option<Id>; 3], out: Id, p: Prm, groups: [u32; 2]) {
        let pipe = self.g.pipe(entry);
        self.dispatch(&pipe, entry, ins, out, &p.bytes(), groups);
    }
    fn dispatch(&mut self, pipe: &wgpu::ComputePipeline, entry: &str, ins: [Option<Id>; 3], out: Id, params: &[u8], groups: [u32; 2]) {
        let u = self.g.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("fx params"), contents: params, usage: wgpu::BufferUsages::UNIFORM });
        let at = |i: Option<Id>| i.map_or(&self.g.dummy, |i| &self.bufs[i].0);
        let entries = [
            wgpu::BindGroupEntry { binding: 0, resource: at(ins[0]).as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: at(ins[1]).as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: at(ins[2]).as_entire_binding() },
            wgpu::BindGroupEntry { binding: 3, resource: self.bufs[out].0.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 4, resource: u.as_entire_binding() },
        ];
        let bg = self.g.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.g.group, entries: &entries });
        {
            let mut cp = self.enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some(entry), timestamp_writes: None });
            cp.set_pipeline(pipe);
            cp.set_bind_group(0, &bg, &[]);
            cp.dispatch_workgroups(groups[0].max(1), groups[1].max(1), 1);
        }
        self.keep.push(u);
    }
    /// One pass over every pixel of `out`.
    fn each(&mut self, entry: &'static str, ins: [Option<Id>; 3], out: Id, p: Prm) {
        let (w, h) = self.size(out);
        self.pass(entry, ins, out, p, [w.div_ceil(8), h.div_ceil(8)]);
    }
    /// Run everything and bring the picture `out` back.
    fn finish(self, out: Id) -> Option<Pixmap> {
        let (buf, w, h) = &self.bufs[out];
        let size = *w as u64 * *h as u64 * 4;
        let back = self.g.device.create_buffer(&wgpu::BufferDescriptor { label: Some("fx back"), size, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let mut enc = self.enc;
        enc.copy_buffer_to_buffer(buf, 0, &back, 0, size);
        self.g.queue.submit([enc.finish()]);
        let slice = back.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| { let _ = tx.send(r); });
        self.g.device.poll(wgpu::Maintain::Wait);
        rx.recv().ok()?.ok()?;
        let data = slice.get_mapped_range().to_vec();
        back.unmap();
        Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(*w, *h)?)
    }
}

impl Gpu {
    fn new(device: Arc<wgpu::Device>, queue: Arc<wgpu::Queue>) -> Option<Gpu> {
        device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("fx"), source: wgpu::ShaderSource::Wgsl(include_str!("fx.wgsl").into()) });
        let storage = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding, visibility: wgpu::ShaderStages::COMPUTE, count: None,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only }, has_dynamic_offset: false, min_binding_size: None },
        };
        let group = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("fx"), entries: &[
            storage(0, true), storage(1, true), storage(2, true), storage(3, false),
            wgpu::BindGroupLayoutEntry { binding: 4, visibility: wgpu::ShaderStages::COMPUTE, count: None, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None } },
        ] });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("fx"), bind_group_layouts: &[&group], push_constant_ranges: &[] });
        let dummy = device.create_buffer(&wgpu::BufferDescriptor { label: Some("fx none"), size: 16, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false });
        let bad = block_on(device.pop_error_scope());
        if let Some(e) = bad { crate::fxlog!("gpu: shaders refused: {e}"); return None }
        let l = device.limits();
        let max = (l.max_storage_buffer_binding_size as u64).min(l.max_buffer_size);
        Some(Gpu { device, queue, module, group, layout, pipes: Mutex::new(HashMap::new()), addons: Mutex::new(HashMap::new()), dummy, max, busy: Mutex::new(()), broken: AtomicBool::new(false) })
    }
    fn pipe(&self, entry: &'static str) -> Arc<wgpu::ComputePipeline> {
        let mut m = self.pipes.lock().unwrap_or_else(|e| e.into_inner());
        m.entry(entry).or_insert_with(|| Arc::new(self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry), layout: Some(&self.layout), module: &self.module, entry_point: entry,
            compilation_options: Default::default(), cache: None,
        }))).clone()
    }
    /// The passes `f` records, run with errors caught: any error, and the card is left alone
    /// from then on.
    fn run(&self, f: impl FnOnce(&mut Run) -> Option<Id>) -> Option<Pixmap> {
        self.attempt(f).unwrap_or_else(|e| {
            crate::fxlog!("gpu: error, effects back on the CPU: {e}");
            self.broken.store(true, Ordering::Relaxed);
            None
        })
    }
    /// The passes `f` records, run with errors caught and told.
    fn attempt(&self, f: impl FnOnce(&mut Run) -> Option<Id>) -> Result<Option<Pixmap>, String> {
        let _one = self.busy.lock().unwrap_or_else(|e| e.into_inner());
        self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("fx") });
        let mut r = Run { g: self, enc, bufs: vec![], keep: vec![] };
        let out = f(&mut r);
        let pic = match out { Some(o) => r.finish(o), None => { self.queue.submit([r.enc.finish()]); None } };
        let invalid = block_on(self.device.pop_error_scope());
        let memory = block_on(self.device.pop_error_scope());
        match invalid.or(memory) { Some(e) => Err(e.to_string()), None => Ok(pic) }
    }
    /// An addon's effect over `src`: `scale` pixels per scene pixel, `org` where the camera frame
    /// starts in the picture, `size` the frame in scene pixels, `frame` from 1. An error is the
    /// addon's alone: the app's own effects stay on the card.
    pub fn addon(&self, e: &crate::addons::Effect, src: &Pixmap, v: &[f32], scale: f32, org: [f32; 2], size: [f32; 2], frame: f32) -> Result<Option<Pixmap>, String> {
        let (w, h) = (src.width(), src.height());
        if !self.fits(w, h) { return Ok(None) }
        let params = |turn: u32| {
            let mut b = Vec::with_capacity(112);
            for x in [w, h, !e.generator as u32, turn] { b.extend(x.to_le_bytes()) }
            for x in [org[0], org[1], size[0], size[1], frame, scale, e.passes as f32, e.generator as u32 as f32] { b.extend(x.to_le_bytes()) }
            for i in 0..16 { b.extend(v.get(i).copied().unwrap_or(0.0).to_le_bytes()) }
            b
        };
        self.attempt(|r| {
            let pipe = {
                let mut m = self.addons.lock().unwrap_or_else(|e| e.into_inner());
                if m.len() > 64 && !m.contains_key(&e.hash) { m.clear() }
                m.entry(e.hash).or_insert_with(|| {
                    let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("addon"), source: wgpu::ShaderSource::Wgsl(e.code.as_str().into()) });
                    Arc::new(self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some("addon"), layout: Some(&self.layout), module: &module, entry_point: "aninim_main", compilation_options: Default::default(), cache: None }))
                }).clone()
            };
            let first = r.upload(src);
            // The passes write to two pictures in turn, whatever their number.
            let outs = [r.image(w, h, 1), r.image(w, h, 1)];
            let mut cur = first;
            for t in 0..e.passes.max(1) {
                let out = outs[t as usize % 2];
                r.dispatch(&pipe, "addon", [Some(cur), Some(first), None], out, &params(t), [w.div_ceil(8), h.div_ceil(8)]);
                cur = out;
            }
            Some(cur)
        })
    }
    fn fits(&self, w: u32, h: u32) -> bool { w > 0 && h > 0 && w as u64 * h as u64 * 4 <= self.max }

    /// The Box blur of `blur`, for `sigma`: three passes across, three down.
    fn blur(r: &mut Run, src: Id, sigma: f32) -> Id {
        let rad = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).round() as i32;
        if rad <= 0 { return src }
        let (w, h) = r.size(src);
        let mut p = Prm::new(w, h);
        p.i[0] = rad;
        let mut cur = src;
        for (entry, n) in [("hbox", h), ("hbox", h), ("hbox", h), ("vbox", w), ("vbox", w), ("vbox", w)] {
            let out = r.image(w, h, 1);
            r.pass(entry, [Some(cur), None, None], out, p, [n.div_ceil(64), 1]);
            cur = out;
        }
        cur
    }

    /// The filter `kind` on the card, as `node_fx::filter` gives it; None to use the CPU.
    pub fn filter(&self, kind: Kind, src: &Pixmap, v: &[f32], s: f32, org: [f32; 2]) -> Option<Pixmap> {
        use Kind::*;
        let (w, h) = (src.width(), src.height());
        if !self.fits(w, h) { return None }
        let code = match kind { Hsv => 0, Balance => 1, BrightContrast => 2, Invert => 3, Levels => 4, Tint => 5, Posterize => 6, LumaKey => 7, ChromaKey => 8, _ => -1 };
        let at = |i: usize| v.get(i).copied().unwrap_or(0.0);
        let mut p = Prm::new(w, h);
        match kind {
            _ if code >= 0 => {
                p.i[0] = code;
                for i in 0..4 { p.v[i] = at(i) }
                self.run(|r| { let i = r.upload(src); let o = r.image(w, h, 1); r.each("colour", [Some(i), None, None], o, p); Some(o) })
            }
            Gaussian => self.run(|r| { let i = r.upload(src); Some(Self::blur(r, i, at(0) * s)) }),
            Sharpen => self.run(|r| {
                let i = r.upload(src);
                let b = Self::blur(r, i, (at(1) * s).max(0.8));
                let o = r.image(w, h, 1);
                p.v[0] = at(0) / 100.0;
                r.each("sharpen", [Some(i), Some(b), None], o, p);
                Some(o)
            }),
            Directional => {
                let len = at(0) * s;
                let (dy, dx) = at(1).to_radians().sin_cos();
                p.i[0] = len.ceil().clamp(1.0, 64.0) as i32;
                p.v[..3].copy_from_slice(&[len, dx, dy]);
                self.run(|r| { let i = r.upload(src); let o = r.image(w, h, 1); r.each("directional", [Some(i), None, None], o, p); Some(o) })
            }
            Chromatic => {
                let (dy, dx) = at(1).to_radians().sin_cos();
                p.v[..2].copy_from_slice(&[dx * at(0) * s, dy * at(0) * s]);
                self.run(|r| { let i = r.upload(src); let o = r.image(w, h, 1); r.each("chromatic", [Some(i), None, None], o, p); Some(o) })
            }
            Wave => {
                let k = std::f32::consts::TAU / (at(1) * s).max(1.0);
                p.v[..5].copy_from_slice(&[at(0) * s, k, at(2), org[0], org[1]]);
                self.run(|r| { let i = r.upload(src); let o = r.image(w, h, 1); r.each("wave", [Some(i), None, None], o, p); Some(o) })
            }
            Pixelate => {
                p.v[..3].copy_from_slice(&[(at(0) * s).max(1.0), org[0], org[1]]);
                self.run(|r| { let i = r.upload(src); let o = r.image(w, h, 1); r.each("pixelate", [Some(i), None, None], o, p); Some(o) })
            }
            Turbulence => {
                p.v[..5].copy_from_slice(&[at(0) * s * 2.0, 1.0 / (at(1) * s).max(1.0), at(2), org[0], org[1]]);
                self.run(|r| { let i = r.upload(src); let o = r.image(w, h, 1); r.each("turbulence", [Some(i), None, None], o, p); Some(o) })
            }
            Glow => self.run(|r| {
                let i = r.upload(src);
                let mut bp = p;
                bp.v[0] = at(0) / 100.0;
                let bright = r.image(w, h, 1);
                r.each("bright", [Some(i), None, None], bright, bp);
                let rad = at(1) * s;
                let mut fp = p;
                fp.v[1] = at(2) / 100.0;
                let o = r.image(w, h, 1);
                if rad < 0.5 {
                    fp.i[0] = 0;
                    r.each("glow", [Some(bright), None, Some(i)], o, fp);
                    return Some(o);
                }
                // The levels, as `bloom` makes them: halved n times, or until a pixel wide.
                let n = (rad.log2().round().max(1.0) as usize).min(10);
                let mut levels = vec![bright];
                let (mut lw, mut lh) = (w, h);
                for _ in 0..n {
                    if lw < 2 && lh < 2 { break }
                    let (nw, nh) = (lw.div_ceil(2), lh.div_ceil(2));
                    let next = r.image(nw, nh, 4);
                    let mut hp = Prm::new(nw, nh);
                    (hp.bw, hp.bh) = (lw, lh);
                    hp.i[1] = (levels.len() > 1) as i32;
                    r.each("halve", [Some(*levels.last().unwrap()), None, None], next, hp);
                    levels.push(next);
                    (lw, lh) = (nw, nh);
                }
                let count = levels.len();
                fp.v[0] = 3.4 / count as f32 * 1.6;
                if count == 1 {
                    fp.i[0] = 1;
                    r.each("glow", [Some(bright), None, Some(i)], o, fp);
                    return Some(o);
                }
                // Built back up from the smallest to the second largest.
                let mut acc: Option<Id> = None;
                for l in (1..count).rev() {
                    let (gw, gh) = r.size(levels[l]);
                    let mut gp = Prm::new(gw, gh);
                    if let Some(a) = acc { (gp.bw, gp.bh) = r.size(a); gp.i[2] = 1 }
                    let out = r.image(gw, gh, 4);
                    r.each("gather", [Some(levels[l]), acc, None], out, gp);
                    acc = Some(out);
                }
                let acc = acc?;
                fp.i[0] = 2;
                (fp.bw, fp.bh) = r.size(acc);
                r.each("glow", [Some(bright), Some(acc), Some(i)], o, fp);
                Some(o)
            }),
            _ => None,
        }
    }

    /// The noise texture over the canvas `[x0, y0, x1, y1)` of a `w` × `h` picture, as the
    /// NoiseTex node makes it; `k` is its grid step (1: every pixel).
    pub fn noise(&self, w: u32, h: u32, canvas: [u32; 4], k: u32, v: &[f32], s: f32, org: [f32; 2]) -> Option<Pixmap> {
        if !self.fits(w, h) { return None }
        let [x0, y0, x1, y1] = canvas;
        let at = |i: usize| v.get(i).copied().unwrap_or(0.0);
        let mut p = Prm::new(w, h);
        (p.bw, p.bh) = (x1, y1);
        p.v[..5].copy_from_slice(&[at(0) * s, at(1), at(2), org[0], org[1]]);
        self.run(|r| {
            let o = r.image(w, h, 1);
            if k <= 1 {
                p.i = [x0 as i32, y0 as i32, 1, 0];
                r.each("noise", [None, None, None], o, p);
                return Some(o);
            }
            let (gw, gh) = ((x1 - x0) / k + 2, (y1 - y0) / k + 2);
            let grid = r.image(gw, gh, 1);
            let mut gp = p;
            (gp.w, gp.h) = (gw, gh);
            gp.i = [x0 as i32, y0 as i32, k as i32, gw as i32];
            r.each("noise_grid", [None, None, None], grid, gp);
            p.i = [x0 as i32, y0 as i32, k as i32, gw as i32];
            r.each("noise", [Some(grid), None, None], o, p);
            Some(o)
        })
    }
}

/// A card of its own for the tests, if this machine has one.
#[cfg(test)]
impl Gpu {
    pub fn device_queue(&self) -> (Arc<wgpu::Device>, Arc<wgpu::Queue>) { (self.device.clone(), self.queue.clone()) }
}
/// The card tests draw the interface on.
#[cfg(test)]
pub fn device_for_tests() -> Option<(Arc<wgpu::Device>, Arc<wgpu::Queue>)> { for_tests().map(|g| (g.device.clone(), g.queue.clone())) }
#[cfg(test)]
pub fn for_tests() -> Option<&'static Gpu> {
    static T: OnceLock<Option<Gpu>> = OnceLock::new();
    T.get_or_init(|| {
        // Vulkan only, as the app: OpenGL drivers of some laptops crash while adapters are listed.
        let backends = wgpu::util::backend_bits_from_env().unwrap_or(if cfg!(target_os = "macos") { wgpu::Backends::METAL } else { wgpu::Backends::VULKAN });
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..Default::default() });
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() }))?;
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor { label: None, required_features: wgpu::Features::empty(), required_limits: adapter.limits(), memory_hints: Default::default() }, None)).ok()?;
        Gpu::new(Arc::new(device), Arc::new(queue))
    }).as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node_fx::{filter, Kind::*};
    /// A picture with colours, soft edges and transparency.
    fn picture(w: u32, h: u32) -> Pixmap {
        let mut p = Pixmap::new(w, h).unwrap();
        for y in 0..h { for x in 0..w {
            let (cx, cy) = (x as f32 - w as f32 / 2.0, y as f32 - h as f32 / 2.0);
            let d = (cx * cx + cy * cy).sqrt() / (w.min(h) as f32 * 0.35);
            let a = ((1.2 - d) * 255.0).clamp(0.0, 255.0) as u32;
            let c = [(x * 255 / w) as u32, (y * 255 / h) as u32, ((x + y) * 7 % 256) as u32];
            let i = ((y * w + x) * 4) as usize;
            for k in 0..3 { p.data_mut()[i + k] = (c[k] * a / 255) as u8 }
            p.data_mut()[i + 3] = a as u8;
        } }
        p
    }
    fn diff(a: &Pixmap, b: &Pixmap) -> (u8, f64) {
        let d: Vec<u8> = a.data().iter().zip(b.data()).map(|(x, y)| x.abs_diff(*y)).collect();
        (*d.iter().max().unwrap(), d.iter().map(|x| *x as f64).sum::<f64>() / d.len() as f64)
    }
    #[test]
    fn the_card_gives_the_pictures_the_cpu_gives() {
        let Some(g) = for_tests() else { eprintln!("no graphics card: skipped"); return };
        let src = picture(173, 121);
        let org = [11.0, 5.0];
        let mut bad = vec![];
        for (k, v, most) in [
            (Hsv, vec![40.0, 80.0, 120.0], 1), (Balance, vec![30.0, -20.0, 10.0], 1), (BrightContrast, vec![10.0, 40.0], 1),
            (Invert, vec![100.0], 1), (Levels, vec![0.1, 0.8, 1.4], 1), (Tint, vec![0.9, 0.3, 0.1, 60.0], 1), (Posterize, vec![4.0], 1),
            (LumaKey, vec![0.2, 0.6], 1), (ChromaKey, vec![0.5, 0.2, 0.1, 0.3], 1),
            (Gaussian, vec![6.0], 0), (Sharpen, vec![80.0, 2.0], 1), (Directional, vec![12.0, 30.0], 1), (Chromatic, vec![4.0, 20.0], 1),
            (Wave, vec![6.0, 40.0, 0.5], 2), (Pixelate, vec![7.0], 0), (Turbulence, vec![8.0, 30.0, 2.3], 2),
            (Glow, vec![40.0, 25.0, 100.0], 2), (Glow, vec![20.0, 0.2, 150.0], 1), (Glow, vec![10.0, 3.0, 80.0], 2),
        ] {
            let cpu = filter(k, &src, &v, 1.0, org);
            let gpu = g.filter(k, &src, &v, 1.0, org).unwrap_or_else(|| panic!("{k:?} not on the card"));
            let (m, mean) = diff(&cpu, &gpu);
            eprintln!("{k:?} {v:?}: largest difference {m}, mean {mean:.4}");
            // Sines and some colours worked out in floating point may land a unit apart.
            if m > most || mean > 0.05 { bad.push(format!("{k:?}: {m} / {mean:.4}")) }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }
    #[test]
    fn noise_on_the_card_is_the_cpu_noise() {
        let Some(g) = for_tests() else { return };
        for k in [1, 4] {
            let v = [if k == 1 { 6.0 } else { 40.0 }, 1.5, 1.3];
            let gpu = g.noise(120, 90, [10, 7, 110, 83], k, &v, 1.0, [10.0, 7.0]).unwrap();
            let cpu = crate::node_fx::noise_cpu(120, 90, [10, 7, 110, 83], k, &v, 1.0, [10.0, 7.0]);
            let (m, mean) = diff(&cpu, &gpu);
            eprintln!("noise k={k}: largest {m}, mean {mean:.4}");
            assert!(m <= 1 && mean < 0.05, "k={k}: {m} / {mean}");
        }
    }
}

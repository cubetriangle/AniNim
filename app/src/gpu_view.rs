//! Layers mixed on the graphics card as the viewer draws them: blend modes, opacity and masks
//! show at once, without effect preview and without waiting for a render.
//!
//! The drawings the viewer shows live in textures of our own (registered with egui), so the
//! mixer can read them in the same frame they are made or touched up.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use eframe::{egui, egui_wgpu, wgpu};
use wgpu::util::DeviceExt;

use crate::node_fx::Quick;

static STATE: OnceLock<Shared> = OnceLock::new();
struct Shared(egui_wgpu::RenderState);
// SAFETY: a browser runs the app on one thread only.
#[cfg(target_arch = "wasm32")]
unsafe impl Send for Shared {}
#[cfg(target_arch = "wasm32")]
unsafe impl Sync for Shared {}
impl std::ops::Deref for Shared { type Target = egui_wgpu::RenderState; fn deref(&self) -> &Self::Target { &self.0 } }
/// The window's graphics card, for the viewer's textures and the mixer.
pub fn install(rs: &egui_wgpu::RenderState) { let _ = STATE.set(Shared(rs.clone())); }
pub fn ready() -> bool { STATE.get().is_some() }

const RAW: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const SRGB: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// A texture of our own, shown by egui under `id`. Its bytes are premultiplied sRGB, as egui's:
/// egui reads it as sRGB; the mixer reads the bytes as they are (`raw`), as the CPU composite does.
pub struct Native { id: egui::TextureId, tex: wgpu::Texture, raw: wgpu::TextureView, size: [usize; 2] }
impl Drop for Native {
    fn drop(&mut self) { if let Some(rs) = STATE.get() { rs.renderer.write().free_texture(&self.id) } }
}

/// A texture the viewer shows: ours when the window draws with wgpu, egui's otherwise.
#[derive(Clone)]
pub enum Tex { Egui(egui::TextureHandle), Native(Arc<Native>) }
impl Tex {
    pub fn load(ctx: &egui::Context, name: &str, img: egui::ColorImage, opt: egui::TextureOptions) -> Tex {
        if let Some(rs) = STATE.get() {
            let [w, h] = img.size;
            let max = rs.device.limits().max_texture_dimension_2d as usize;
            if w > 0 && h > 0 && w <= max && h <= max {
                let (tex, raw, srgb) = texture(&rs.device, w as u32, h as u32, SRGB, RAW, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
                write(&rs.queue, &tex, [0, 0], &img);
                let filter = if opt.magnification == egui::TextureFilter::Nearest { wgpu::FilterMode::Nearest } else { wgpu::FilterMode::Linear };
                let id = rs.renderer.write().register_native_texture(&rs.device, &srgb, filter);
                return Tex::Native(Arc::new(Native { id, tex, raw, size: [w, h] }));
            }
        }
        Tex::Egui(ctx.load_texture(name, img, opt))
    }
    pub fn id(&self) -> egui::TextureId { match self { Tex::Egui(h) => h.id(), Tex::Native(n) => n.id } }
    pub fn size(&self) -> [usize; 2] { match self { Tex::Egui(h) => h.size(), Tex::Native(n) => n.size } }
    pub fn set_partial(&mut self, pos: [usize; 2], img: egui::ColorImage, opt: egui::TextureOptions) {
        match self {
            Tex::Egui(h) => h.set_partial(pos, img, opt),
            Tex::Native(n) => if let Some(rs) = STATE.get() {
                if pos[0] + img.size[0] <= n.size[0] && pos[1] + img.size[1] <= n.size[1] { write(&rs.queue, &n.tex, [pos[0] as u32, pos[1] as u32], &img) }
            },
        }
    }
    /// The whole picture replaced: in place when it is the same size, by a new texture otherwise
    /// (the old one is handed to `old`, to be let go a few frames later).
    pub fn set(&mut self, ctx: &egui::Context, img: egui::ColorImage, opt: egui::TextureOptions, old: impl FnOnce(Tex)) {
        match self {
            Tex::Egui(h) => h.set(img, opt),
            Tex::Native(n) if n.size == img.size => self.set_partial([0, 0], img, opt),
            Tex::Native(_) => { let new = Tex::load(ctx, "drawing", img, opt); old(std::mem::replace(self, new)) }
        }
    }
    fn raw(&self) -> Option<&wgpu::TextureView> { match self { Tex::Native(n) => Some(&n.raw), Tex::Egui(_) => None } }
}

fn texture(device: &wgpu::Device, w: u32, h: u32, format: wgpu::TextureFormat, other: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> (wgpu::Texture, wgpu::TextureView, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("aninim view"), size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[other],
    });
    let view = |f| tex.create_view(&wgpu::TextureViewDescriptor { format: Some(f), ..Default::default() });
    let (raw, srgb) = (view(RAW), view(SRGB));
    (tex, raw, srgb)
}
fn write(queue: &wgpu::Queue, tex: &wgpu::Texture, at: [u32; 2], img: &egui::ColorImage) {
    let [w, h] = img.size;
    if w == 0 || h == 0 { return }
    let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
    queue.write_texture(
        wgpu::ImageCopyTexture { texture: tex, mip_level: 0, origin: wgpu::Origin3d { x: at[0], y: at[1], z: 0 }, aspect: wgpu::TextureAspect::All },
        &bytes,
        wgpu::ImageDataLayout { offset: 0, bytes_per_row: Some(4 * w as u32), rows_per_image: Some(h as u32) },
        wgpu::Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 },
    );
}

/// A layer as the viewer shows it: its texture, where its corners land in the picture mixed
/// (pixels; top left, top right, bottom right, bottom left of the texture) and its opacity.
pub struct Leaf { pub tex: Tex, pub corners: [[f32; 2]; 4], pub opacity: f32, /** Of its colours: the same, but for onion skins. */ pub light: f32 }

const QUAD: &str = r#"
struct Quad { p: array<vec4<f32>, 2>, o: vec4<f32> }
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var smp: sampler;
@group(0) @binding(2) var<uniform> q: Quad;
struct V { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> }
@vertex fn vs(@builtin(vertex_index) i: u32) -> V {
    var order = array<u32, 6>(0u, 1u, 2u, 0u, 2u, 3u);
    var uvs = array<vec2<f32>, 4>(vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0));
    let k = order[i];
    var c = q.p[0].xy;
    if k == 1u { c = q.p[0].zw; } else if k == 2u { c = q.p[1].xy; } else if k == 3u { c = q.p[1].zw; }
    var o: V;
    o.pos = vec4<f32>(c, 0.0, 1.0);
    o.uv = uvs[k];
    return o;
}
@fragment fn fs(v: V) -> @location(0) vec4<f32> { return textureSample(tex, smp, v.uv) * vec4<f32>(q.o.yyy, q.o.x); }
"#;

const MIX: &str = r#"
struct Op { op: u32, mode: u32, linear: u32, has: u32, k: f32, p0: f32, p1: f32, p2: f32 }
@group(0) @binding(0) var ta: texture_2d<f32>;
@group(0) @binding(1) var tb: texture_2d<f32>;
@group(0) @binding(2) var tm: texture_2d<f32>;
@group(0) @binding(3) var<uniform> u: Op;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1), 0.0, 1.0);
}
fn lin(v: vec3<f32>) -> vec3<f32> { return select(pow((v + 0.055) / 1.055, vec3<f32>(2.4)), v / 12.92, v <= vec3<f32>(0.04045)); }
fn enc(v: vec3<f32>) -> vec3<f32> { return select(1.055 * pow(v, vec3<f32>(1.0 / 2.4)) - 0.055, v * 12.92, v <= vec3<f32>(0.0031308)); }
fn sep(m: u32, b: f32, f: f32) -> f32 {
    switch m {
        case 1u: { return b * f; }
        case 2u: { return b + f - b * f; }
        case 3u: { if b <= 0.5 { return 2.0 * b * f; } return 1.0 - 2.0 * (1.0 - b) * (1.0 - f); }
        case 4u: { return min(b + f, 1.0); }
        case 5u: {
            if f <= 0.5 { return b - (1.0 - 2.0 * f) * b * (1.0 - b); }
            var d = sqrt(b);
            if b <= 0.25 { d = ((16.0 * b - 12.0) * b + 4.0) * b; }
            return b + (2.0 * f - 1.0) * (d - b);
        }
        case 6u: { if b <= 0.0 { return 0.0; } if f >= 1.0 { return 1.0; } return min(b / (1.0 - f), 1.0); }
        case 7u: { return abs(b - f); }
        case 8u: { return min(b, f); }
        case 9u: { return max(b, f); }
        case 10u: { if b >= 1.0 { return 1.0; } if f <= 0.0 { return 0.0; } return 1.0 - min((1.0 - b) / f, 1.0); }
        case 11u: { if f <= 0.5 { return 2.0 * b * f; } return 1.0 - 2.0 * (1.0 - b) * (1.0 - f); }
        case 12u: { return b + f - 2.0 * b * f; }
        default: { return f; }
    }
}
fn lum(c: vec3<f32>) -> f32 { return 0.3 * c.r + 0.59 * c.g + 0.11 * c.b; }
fn set_lum(c0: vec3<f32>, l0: f32) -> vec3<f32> {
    let c = c0 + (l0 - lum(c0));
    let l = lum(c);
    let n = min(c.r, min(c.g, c.b));
    let x = max(c.r, max(c.g, c.b));
    if n < 0.0 { return l + (c - l) * l / max(l - n, 1e-6); }
    if x > 1.0 { return l + (c - l) * (1.0 - l) / max(x - l, 1e-6); }
    return c;
}
fn sat(c: vec3<f32>) -> f32 { return max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b)); }
fn set_sat(c: vec3<f32>, s: f32) -> vec3<f32> {
    let n = min(c.r, min(c.g, c.b));
    let x = max(c.r, max(c.g, c.b));
    if x - n <= 1e-6 { return vec3<f32>(0.0); }
    return (c - n) * s / (x - n);
}
fn whole(m: u32, b: vec3<f32>, f: vec3<f32>) -> vec3<f32> {
    switch m {
        case 13u: { return set_lum(set_sat(f, sat(b)), lum(b)); }
        case 14u: { return set_lum(set_sat(b, sat(f)), lum(b)); }
        case 15u: { return set_lum(f, lum(b)); }
        default: { return set_lum(b, lum(f)); }
    }
}
// Hue, saturation, colour and luminosity as the CPU composite (Skia's pipeline) works them out,
// on premultiplied colours, quirks included.
fn sk_clip(c: vec3<f32>, a: f32) -> vec3<f32> {
    let mn = min(c.r, min(c.g, c.b));
    let mx = max(c.r, max(c.g, c.b));
    let l = lum(c);
    var o = c;
    if mx < 0.0 { o = l + (c - l) * l / (l - mn); }
    if mx > a { o = l + (o - l) * (a - l) / (mx - l); }
    return max(o, vec3<f32>(0.0));
}
fn sk_sat(c: vec3<f32>, s: f32) -> vec3<f32> {
    let mn = min(c.r, min(c.g, c.b));
    let sa = max(c.r, max(c.g, c.b)) - mn;
    if sa == 0.0 { return vec3<f32>(0.0); }
    return (c - mn) * s / sa;
}
fn sk_lum(c: vec3<f32>, l: f32) -> vec3<f32> { return c + (l - lum(c)); }
fn skia(m: u32, s: vec4<f32>, d: vec4<f32>) -> vec4<f32> {
    let a = s.a;
    let da = d.a;
    var rr: vec3<f32>;
    switch m {
        case 13u: { rr = sk_lum(sk_sat(s.rgb * a, sat(d.rgb) * a), lum(d.rgb) * a); }
        case 14u: { rr = sk_lum(sk_sat(d.rgb * a, sat(s.rgb) * da), lum(d.rgb) * a); }
        case 15u: { rr = sk_lum(s.rgb * da, lum(d.rgb) * a); }
        default: { rr = sk_lum(d.rgb * a, lum(s.rgb) * da); }
    }
    rr = sk_clip(rr, a * da);
    return vec4<f32>(s.rgb * (1.0 - da) + d.rgb * (1.0 - a) + rr, a + da - a * da);
}
fn blend(d: vec4<f32>, s: vec4<f32>) -> vec4<f32> {
    let sa = s.a;
    let da = d.a;
    if sa <= 0.0 { return d; }
    if u.linear == 0u && u.mode == 0u { return s + d * (1.0 - sa); }
    if u.linear == 0u && u.mode == 4u { return min(s + d, vec4<f32>(1.0)); }
    if u.linear == 0u && u.mode >= 13u { return clamp(skia(u.mode, s, d), vec4<f32>(0.0), vec4<f32>(1.0)); }
    let a = sa + da - sa * da;
    var cs = clamp(s.rgb / sa, vec3<f32>(0.0), vec3<f32>(1.0));
    var cb = vec3<f32>(0.0);
    if da > 0.0 { cb = clamp(d.rgb / da, vec3<f32>(0.0), vec3<f32>(1.0)); }
    if u.linear != 0u { cs = lin(cs); cb = lin(cb); }
    var mixed = vec3<f32>(sep(u.mode, cb.r, cs.r), sep(u.mode, cb.g, cs.g), sep(u.mode, cb.b, cs.b));
    if u.mode >= 13u { mixed = whole(u.mode, cb, cs); }
    var c = clamp(((1.0 - sa) * da * cb + (1.0 - da) * sa * cs + sa * da * mixed) / max(a, 1e-5), vec3<f32>(0.0), vec3<f32>(1.0));
    if u.linear != 0u { c = enc(c); }
    return vec4<f32>(c * a, a);
}
@fragment fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let c = vec2<i32>(pos.xy);
    var a = vec4<f32>(0.0);
    var b = vec4<f32>(0.0);
    var m = 0.0;
    if (u.has & 1u) != 0u { a = textureLoad(ta, c, 0); }
    if (u.has & 2u) != 0u { b = textureLoad(tb, c, 0); }
    if (u.has & 4u) != 0u { m = textureLoad(tm, c, 0).a; }
    switch u.op {
        case 0u: { return blend(a, b * select(1.0, m, (u.has & 4u) != 0u) * u.k); }
        case 1u: { return a * m; }
        case 2u: { return vec4<f32>(1.0 - m); }
        case 3u: { return a * (1.0 - m) + b * m; }
        default: { return a * u.k; }
    }
}
"#;

/// A picture being mixed, on the card.
pub struct Target { tex: wgpu::Texture, view: wgpu::TextureView, size: (u32, u32) }

pub struct Mixer {
    device: Arc<wgpu::Device>,
    /// Read back from, in tests.
    #[cfg_attr(not(test), allow(dead_code))]
    queue: Arc<wgpu::Queue>,
    quad: wgpu::RenderPipeline,
    quad_bgl: wgpu::BindGroupLayout,
    mix: wgpu::RenderPipeline,
    mix_bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// Bound where a pass reads nothing.
    dummy: wgpu::TextureView,
    pool: Vec<Target>,
}

impl Mixer {
    pub fn new(device: Arc<wgpu::Device>, queue: Arc<wgpu::Queue>) -> Mixer {
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding, visibility: wgpu::ShaderStages::FRAGMENT, count: None,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        };
        let uniform = |binding| wgpu::BindGroupLayoutEntry {
            binding, visibility: wgpu::ShaderStages::VERTEX_FRAGMENT, count: None,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
        };
        let quad_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("quad"), entries: &[
            tex_entry(0),
            wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering) },
            uniform(2),
        ] });
        let mix_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("mix"), entries: &[tex_entry(0), tex_entry(1), tex_entry(2), uniform(3)] });
        let pipe = |src: &str, bgl: &wgpu::BindGroupLayout, blend: Option<wgpu::BlendState>| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("mixer"), source: wgpu::ShaderSource::Wgsl(src.into()) });
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[bgl], push_constant_ranges: &[] });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("mixer"), layout: Some(&layout),
                vertex: wgpu::VertexState { module: &module, entry_point: "vs", compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState { module: &module, entry_point: "fs", compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format: RAW, blend, write_mask: wgpu::ColorWrites::ALL })] }),
                primitive: wgpu::PrimitiveState::default(), depth_stencil: None, multisample: wgpu::MultisampleState::default(), multiview: None, cache: None,
            })
        };
        let quad = pipe(QUAD, &quad_bgl, Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING));
        let mix = pipe(MIX, &mix_bgl, None);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let (_t, dummy, _) = texture(&device, 1, 1, RAW, SRGB, wgpu::TextureUsages::TEXTURE_BINDING);
        Mixer { device, queue, quad, quad_bgl, mix, mix_bgl, sampler, dummy, pool: vec![] }
    }
    fn take(&mut self, w: u32, h: u32) -> Target {
        if let Some(i) = self.pool.iter().position(|t| t.size == (w, h)) { return self.pool.swap_remove(i) }
        let (tex, view, _) = texture(&self.device, w, h, RAW, SRGB, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC);
        Target { tex, view, size: (w, h) }
    }
    fn give(&mut self, t: Option<Target>) {
        let Some(t) = t else { return };
        self.pool.retain(|p| p.size == t.size);
        if self.pool.len() < 6 { self.pool.push(t) }
    }
    fn pass<'e>(enc: &'e mut wgpu::CommandEncoder, out: &'e Target) -> wgpu::RenderPass<'e> {
        enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("mixer"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &out.view, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store } })],
            depth_stencil_attachment: None, timestamp_writes: None, occlusion_query_set: None,
        })
    }
    /// Whether every layer the program shows has a texture the mixer can read.
    pub fn can(q: &Quick, leaves: &HashMap<u32, Leaf>) -> bool {
        let all = |v: &[Option<&Quick>]| v.iter().flatten().all(|q| Self::can(q, leaves));
        match q {
            Quick::Layer(o) => leaves.get(o).map_or(true, |l| l.tex.raw().is_some()),
            Quick::Blend { bg, fg, mask, .. } => all(&[bg.as_deref(), Some(fg), mask.as_deref()]),
            Quick::Alpha(a, m) => all(&[Some(a), Some(m)]),
            Quick::Invert(m) | Quick::Fade(m, _) => Self::can(m, leaves),
            Quick::Mix(a, b, m) => all(&[a.as_deref(), b.as_deref(), Some(m)]),
        }
    }
    /// The program mixed at `w` × `h` pixels, its passes recorded in `enc`: None where it shows
    /// nothing.
    pub fn eval(&mut self, enc: &mut wgpu::CommandEncoder, q: &Quick, leaves: &HashMap<u32, Leaf>, w: u32, h: u32, linear: bool) -> Option<Target> {
        let ev = |q: &Option<Box<Quick>>, s: &mut Self, enc: &mut wgpu::CommandEncoder| q.as_ref().and_then(|q| s.eval(enc, q, leaves, w, h, linear));
        match q {
            Quick::Layer(obj) => {
                let leaf = leaves.get(obj)?;
                let raw = leaf.tex.raw()?;
                if leaf.opacity <= 0.0 { return None }
                let ndc = leaf.corners.map(|[x, y]| [x / w as f32 * 2.0 - 1.0, 1.0 - y / h as f32 * 2.0]);
                let mut u = [0f32; 12];
                for (i, c) in ndc.iter().enumerate() { u[i * 2] = c[0]; u[i * 2 + 1] = c[1] }
                (u[8], u[9]) = (leaf.opacity.min(1.0), leaf.light.min(1.0));
                let buf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytes(&u), usage: wgpu::BufferUsages::UNIFORM });
                let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.quad_bgl, entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(raw) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: buf.as_entire_binding() },
                ] });
                let out = self.take(w, h);
                {
                    let mut p = Self::pass(enc, &out);
                    p.set_pipeline(&self.quad);
                    p.set_bind_group(0, &bg, &[]);
                    p.draw(0..6, 0..1);
                }
                Some(out)
            }
            Quick::Blend { bg, fg, mask, mode, k } => {
                let a = ev(bg, self, enc);
                let b = self.eval(enc, fg, leaves, w, h, linear);
                let m = ev(mask, self, enc);
                // Nothing on top, or a mask that lets nothing through: the background alone.
                if b.is_none() || (mask.is_some() && m.is_none()) || *k <= 0.0 { self.give(b); self.give(m); return a }
                self.op(enc, 0, *mode as u32, *k, linear, a, b, m, mask.is_some())
            }
            Quick::Alpha(s, m) => {
                let s = self.eval(enc, s, leaves, w, h, linear)?;
                let Some(m) = self.eval(enc, m, leaves, w, h, linear) else { self.give(Some(s)); return None };
                self.op(enc, 1, 0, 1.0, linear, Some(s), None, Some(m), true)
            }
            Quick::Invert(m) => {
                let m = self.eval(enc, m, leaves, w, h, linear);
                let t = self.take(w, h);
                self.give(Some(t));
                self.op(enc, 2, 0, 1.0, linear, None, None, m, true)
            }
            Quick::Mix(a, b, m) => {
                let a = ev(a, self, enc);
                let b = ev(b, self, enc);
                let Some(m) = self.eval(enc, m, leaves, w, h, linear) else { self.give(b); return a };
                if a.is_none() && b.is_none() { self.give(Some(m)); return None }
                self.op(enc, 3, 0, 1.0, linear, a, b, Some(m), true)
            }
            Quick::Fade(i, o) => {
                let i = self.eval(enc, i, leaves, w, h, linear)?;
                self.op(enc, 4, 0, *o, linear, Some(i), None, None, false)
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn op(&mut self, enc: &mut wgpu::CommandEncoder, op: u32, mode: u32, k: f32, linear: bool, a: Option<Target>, b: Option<Target>, m: Option<Target>, _masked: bool) -> Option<Target> {
        let (w, h) = a.as_ref().or(b.as_ref()).or(m.as_ref()).map(|t| t.size)?;
        let has = a.is_some() as u32 | (b.is_some() as u32) << 1 | (m.is_some() as u32) << 2;
        let mut u = [0u32; 8];
        u[..4].copy_from_slice(&[op, mode, linear as u32, has]);
        u[4] = k.to_bits();
        let buf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytes(&u), usage: wgpu::BufferUsages::UNIFORM });
        fn view<'a>(t: &'a Option<Target>, dummy: &'a wgpu::TextureView) -> &'a wgpu::TextureView { t.as_ref().map_or(dummy, |t| &t.view) }
        let view = |t| view(t, &self.dummy);
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.mix_bgl, entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view(&a)) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(view(&b)) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(view(&m)) },
            wgpu::BindGroupEntry { binding: 3, resource: buf.as_entire_binding() },
        ] });
        let out = self.take(w, h);
        {
            let mut p = Self::pass(enc, &out);
            p.set_pipeline(&self.mix);
            p.set_bind_group(0, &group, &[]);
            p.draw(0..3, 0..1);
        }
        self.give(a);
        self.give(b);
        self.give(m);
        Some(out)
    }
    #[cfg(test)]
    pub fn read(&self, t: &Target) -> Vec<u8> {
        let (w, h) = t.size;
        let row = (w * 4).div_ceil(256) * 256;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (row * h) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(t.tex.as_image_copy(), wgpu::ImageCopyBuffer { buffer: &buf, layout: wgpu::ImageDataLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) } }, wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 });
        self.queue.submit([enc.finish()]);
        let s = buf.slice(..);
        s.map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::Maintain::Wait);
        let data = s.get_mapped_range();
        (0..h).flat_map(|y| data[(y * row) as usize..(y * row + w * 4) as usize].to_vec()).collect()
    }
}

fn bytes<T: Copy>(v: &[T]) -> &[u8] {
    // Plain numbers, read as bytes.
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

/// The mixer of the window, and the picture it shows.
struct Shown { mixer: Mixer, out: Option<(wgpu::Texture, egui::TextureId, (u32, u32))> }
static SHOWN: Mutex<Option<Shown>> = Mutex::new(None);

/// The program mixed at `w` × `h` pixels, as a texture egui can show: `Some(None)` when it shows
/// nothing, None when it cannot be mixed here (the caller shows the scene another way).
pub fn mix(q: &Quick, leaves: &HashMap<u32, Leaf>, w: u32, h: u32, linear: bool) -> Option<Option<egui::TextureId>> {
    let rs = STATE.get()?;
    let max = rs.device.limits().max_texture_dimension_2d;
    if w == 0 || h == 0 || w > max || h > max || !Mixer::can(q, leaves) { return None }
    let mut g = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    let s = g.get_or_insert_with(|| Shown { mixer: Mixer::new(rs.device.clone(), rs.queue.clone()), out: None });
    let mut enc = rs.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("mixer") });
    let Some(t) = s.mixer.eval(&mut enc, q, leaves, w, h, linear) else { return Some(None) };
    if s.out.as_ref().map(|o| o.2) != Some((w, h)) {
        let (tex, _, srgb) = texture(&rs.device, w, h, RAW, SRGB, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
        let mut r = rs.renderer.write();
        let id = match s.out.take() {
            Some((_, id, _)) => { r.update_egui_texture_from_wgpu_texture(&rs.device, &srgb, wgpu::FilterMode::Linear, id); id }
            None => r.register_native_texture(&rs.device, &srgb, wgpu::FilterMode::Linear),
        };
        s.out = Some((tex, id, (w, h)));
    }
    let (out, id, _) = s.out.as_ref()?;
    enc.copy_texture_to_texture(t.tex.as_image_copy(), out.as_image_copy(), wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 });
    rs.queue.submit([enc.finish()]);
    let id = *id;
    s.mixer.give(Some(t));
    Some(Some(id))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::model::{LevelKind, Project};
    use crate::node_fx::Kind;

    /// A texture the mixer can read, made from premultiplied bytes.
    fn leaf_tex(device: &wgpu::Device, queue: &wgpu::Queue, w: u32, h: u32, px: &[u8]) -> Tex {
        let (tex, raw, _) = texture(device, w, h, SRGB, RAW, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
        write(queue, &tex, [0, 0], &egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], px));
        Tex::Native(Arc::new(Native { id: egui::TextureId::User(u64::MAX), tex, raw, size: [w as usize, h as usize] }))
    }
    /// The scene of `p` mixed on the card at its own size, as the viewer would.
    fn mixed(p: &Project) -> Option<Vec<u8>> { mixed_over(p, &[]) }
    fn mixed_over(p: &Project, skins: &[crate::render::Skin]) -> Option<Vec<u8>> {
        let (device, queue) = crate::gpu_fx::for_tests()?.device_queue();
        let q = crate::render::quick(p, 0, false, false, skins).expect("layers, blends and masks only")?;
        let (w, h) = (p.width, p.height);
        let cam = p.world(p.camera, 0.0).inverse();
        let view = crate::model::Mat::translate(w as f32 / 2.0, h as f32 / 2.0).mul(cam);
        let mut leaves = HashMap::new();
        for c in p.columns.iter().enumerate().filter(|c| c.1.visible) {
            let Some(crate::model::Drawing::Raster(r)) = p.drawing(c.0, 0) else { continue };
            let m = view.mul(p.world(c.1.obj, 0.0));
            let (dw, dh) = (r.w as f32, r.h as f32);
            let corners = [(-dw / 2.0, -dh / 2.0), (dw / 2.0, -dh / 2.0), (dw / 2.0, dh / 2.0), (-dw / 2.0, dh / 2.0)].map(|q| { let (x, y) = m.apply(q.0, q.1); [x, y] });
            leaves.insert(c.1.obj, Leaf { tex: leaf_tex(&device, &queue, r.w, r.h, &r.px.full()), corners, opacity: p.opacity(c.1.obj, 0.0), light: p.opacity(c.1.obj, 0.0) });
        }
        for (i, s) in skins.iter().enumerate() {
            // Its own picture tinted, straight from the render: only where it goes is tested here.
            let pm = crate::render::skin_picture(p, s, view, w, h);
            let corners = [[0.0, 0.0], [w as f32, 0.0], [w as f32, h as f32], [0.0, h as f32]];
            leaves.insert(crate::node_fx::skin_leaf(i), Leaf { tex: leaf_tex(&device, &queue, w, h, pm.data()), corners, opacity: 1.0, light: 1.0 });
        }
        let mut mx = Mixer::new(device.clone(), queue.clone());
        let mut enc = device.create_command_encoder(&Default::default());
        let t = mx.eval(&mut enc, &q, &leaves, w, h, p.profile == crate::model::Profile::Linear);
        queue.submit([enc.finish()]);
        Some(t.map_or(vec![0; (w * h * 4) as usize], |t| mx.read(&t)))
    }
    /// Three layers: red, a blue disc, a green bar.
    fn scene() -> (Project, [u32; 3]) {
        let mut p = Project::new();
        (p.width, p.height) = (48, 32);
        let mut objs = [0; 3];
        for (i, o) in objs.iter_mut().enumerate() {
            let c = if i == 0 { 0 } else { p.add_column(LevelKind::Raster) };
            let r = p.ensure_drawing(c, 0, false).unwrap().edit_raster().unwrap();
            let (w, h) = (r.w, r.h);
            for y in 0..h { for x in 0..w {
                let k = ((y * w + x) * 4) as usize;
                let px: [u8; 4] = match i {
                    0 => [200, 40, 30, 255],
                    1 => { let d = ((x as f32 - 20.0).powi(2) + (y as f32 - 16.0).powi(2)).sqrt(); let a = ((12.0 - d) * 60.0).clamp(0.0, 255.0) as u32; [(40 * a / 255) as u8, (90 * a / 255) as u8, (220 * a / 255) as u8, a as u8] }
                    _ => if (30..40).contains(&x) { [12, 110, 40, 160] } else { [0; 4] },
                };
                r.px.edit()[k..k + 4].copy_from_slice(&px);
            } }
            *o = p.columns[c].obj;
        }
        (p, objs)
    }
    fn compare(p: &Project, what: &str) { if let Some(e) = differ(p, what) { panic!("{e}") } }
    fn differ(p: &Project, what: &str) -> Option<String> {
        let Some(gpu) = mixed(p) else { eprintln!("no graphics card: skipped"); return None };
        let cpu = crate::render::render_frame(p, 0, 1.0, false);
        let d: Vec<u8> = cpu.data().iter().zip(&gpu).map(|(a, b)| a.abs_diff(*b)).collect();
        let m = *d.iter().max().unwrap();
        let mean = d.iter().map(|x| *x as f64).sum::<f64>() / d.len() as f64;
        eprintln!("{what}: largest {m}, mean {mean:.4}");
        (m > 3 || mean > 0.2).then(|| format!("{what}: the card shows {m} / {mean:.4} away from the render"))
    }
    #[test]
    fn the_viewer_mixes_layers_as_the_render_does() {
        let (mut p, objs) = scene();
        compare(&p, "normal");
        let mut bad = vec![];
        for mode in 0..crate::node_fx::BLENDS.len() {
            // The disc over the red, then the bar over both, each in the mode.
            for o in [1, 2] {
                p.graph.set_blend(objs[o], mode);
                bad.extend(differ(&p, &format!("{} ({o})", crate::node_fx::BLENDS[mode].0)));
                p.graph.set_blend(objs[o], 0);
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
        p.profile = crate::model::Profile::Linear;
        for mode in [0, 1, 4, 7, 13, 16] { p.graph.set_blend(objs[1], mode); compare(&p, &format!("linear {}", crate::node_fx::BLENDS[mode].0)) }
    }
    /// The onion skin of the disc, over the red and under the disc and the bar, whatever blends,
    /// masks and effects the scene has.
    #[test]
    fn onion_skins_are_right_under_their_layer() {
        let (mut p, objs) = scene();
        let col = p.column_of(objs[1]).unwrap();
        // Another drawing of the disc's layer: all black. The bar on top is made opaque.
        p.new_drawing(col, 1);
        for v in p.ensure_drawing(col, 1, false).unwrap().edit_raster().unwrap().px.edit().chunks_exact_mut(4) { v.copy_from_slice(&[0, 0, 0, 255]) }
        let bar = p.column_of(objs[2]).unwrap();
        for v in p.ensure_drawing(bar, 0, false).unwrap().edit_raster().unwrap().px.edit().chunks_exact_mut(4).filter(|v| v[3] > 0) { v.copy_from_slice(&[12, 110, 40, 255]) }
        let skin = crate::render::Skin { col, obj: objs[1], frame: 1, m: p.world(objs[1], 1.0), opacity: 1.0, before: false, tint: [0, 0, 255] };
        let look = |p: &Project, what: &str| {
            let bare = crate::render::render_frame(p, 0, 1.0, false);
            let cpu = crate::render::render_skinned(p, 0, 1.0, false, 0.0, None, &[skin]);
            let at = |pm: &tiny_skia::Pixmap, x: u32, y: u32| { let i = ((y * pm.width() + x) * 4) as usize; <[u8; 4]>::try_from(&pm.data()[i..i + 4]).unwrap() };
            assert_eq!(at(&cpu, 2, 2), [0, 0, 170, 255], "{what}: over the layer below");
            assert_eq!(at(&cpu, 35, 2), at(&bare, 35, 2), "{what}: under the layer above");
            if let Some(gpu) = mixed_over(p, &[skin]) {
                let m = cpu.data().iter().zip(&gpu).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(m <= 3, "{what}: the card is {m} away from the render");
            } else { eprintln!("no graphics card: skipped") }
            at(&cpu, 20, 16)
        };
        assert_eq!(look(&p, "normal"), [40, 90, 220, 255], "under its own drawing");
        // See-through, its colours stronger than its opacity: the card and the render still agree.
        let faint = crate::render::Skin { opacity: 0.35, ..skin };
        if let Some(gpu) = mixed_over(&p, &[faint]) {
            let cpu = crate::render::render_skinned(&p, 0, 1.0, false, 0.0, None, &[faint]);
            assert!(cpu.data().iter().zip(&gpu).all(|(a, b)| a.abs_diff(*b) <= 3), "faint");
        }
        p.graph.set_blend(objs[1], 1);
        assert_eq!(look(&p, "multiply")[..2], [0, 0], "the disc multiplies its onion skin");
        p.graph.set_blend(objs[1], 0);
        // An effect passed over by the mixer, on the layer itself, then a mask that hides the disc.
        let sa = p.graph.add_fx(objs[1], Kind::SetAlpha).unwrap();
        let bar = p.graph.chain(objs[2]).unwrap().layer;
        p.graph.connect(bar, 1, sa, 1);
        assert_eq!(look(&p, "masked"), [0, 0, 170, 255], "the mask of the layer leaves its onion skin whole");
        assert_eq!(p.graph.joins().iter().map(|j| j.2).collect::<Vec<_>>(), [objs[2], objs[1], objs[0]]);
        p.profile = crate::model::Profile::Linear;
        look(&p, "linear");
    }
    #[test]
    fn the_viewer_masks_and_fades_as_the_render_does() {
        let (mut p, objs) = scene();
        // The green bar only where the disc is: Set Alpha with the disc as its mask.
        let disc = p.graph.chain(objs[1]).unwrap().layer;
        let sa = p.graph.add_fx(objs[2], Kind::SetAlpha).unwrap();
        assert!(p.graph.connect(disc, 1, sa, 1));
        compare(&p, "set alpha");
        let inv = p.graph.add(Kind::MaskInvert, [0.0, 0.0]);
        assert!(p.graph.connect(disc, 1, inv, 0) && p.graph.connect(inv, 0, sa, 1));
        compare(&p, "inverted mask");
        // Half opacity by a Blend with nothing on its background, and on a layer.
        let blend = p.graph.add_fx(objs[2], Kind::Blend).unwrap();
        p.graph.node_mut(blend).unwrap().params[0].default = 50.0;
        let o = p.object_mut(objs[1]).unwrap();
        o.channels[crate::model::OPACITY].default = 70.0;
        o.channels[crate::model::OPACITY].keys.clear();
        compare(&p, "opacity");
    }
    #[test]
    fn heavy_effects_are_left_to_effect_preview() {
        let (mut p, objs) = scene();
        assert!(crate::render::quick(&p, 0, false, false, &[]).is_some());
        p.graph.add_fx(objs[1], Kind::Gaussian).unwrap();
        assert!(crate::render::quick(&p, 0, false, false, &[]).is_none(), "a blur needs effect preview");
        let shown = crate::render::quick(&p, 0, true, false, &[]).unwrap().unwrap();
        assert_eq!(shown, crate::render::quick(&{ let (q, _) = scene(); q }, 0, false, false, &[]).unwrap().unwrap(), "without it, the layers mixed as if the blur were not there");
        // As the viewer shows them by default: modes as Normal, masks kept.
        let flat = crate::render::quick(&p, 0, true, true, &[]).unwrap().unwrap();
        p.graph.set_blend(objs[1], 4);
        let disc = p.graph.chain(objs[1]).unwrap().layer;
        assert_ne!(crate::render::quick(&p, 0, true, false, &[]).unwrap().unwrap(), flat);
        assert_eq!(crate::render::quick(&p, 0, true, true, &[]).unwrap().unwrap(), flat);
        let whole = |_| true;
        assert!(p.graph.plain_stack(&whole).is_none() && p.graph.stack_as(&whole, true).is_none(), "the blur is still there");
        let sa = p.graph.add_fx(objs[2], Kind::SetAlpha).unwrap();
        p.graph.connect(disc, 1, sa, 1);
        assert!(format!("{:?}", crate::render::quick(&p, 0, true, true, &[])).contains("Alpha"));
    }
}

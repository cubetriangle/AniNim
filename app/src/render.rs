//! Rasterisation of drawings, scene compositing and GPU texture caching.
use crate::model::{Drawing, Mat, Project, VStroke, Vector};
use crate::node_fx::{blank, Ctx, Store};
#[cfg(test)]
use crate::node_fx::lock;
use std::sync::Mutex;
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use crate::gpu_view::Tex;
use std::collections::HashMap;
use std::sync::Arc;
use tiny_skia::{FillRule, FilterQuality, Paint, Path, PathBuilder, Pixmap, PixmapPaint, Transform};

/// Outline of a variable-width stroke: one quad per segment and one disc per point, all with the
/// same winding so overlaps never cancel.
fn stroke_path(s: &VStroke) -> Option<Path> {
    let mut b = PathBuilder::new();
    if s.fill {
        for c in std::iter::once(&s.pts).chain(&s.holes) {
            for (i, p) in c.iter().enumerate() { if i == 0 { b.move_to(p[0], p[1]) } else { b.line_to(p[0], p[1]) } }
            b.close();
        }
        return b.finish();
    }
    for w in s.pts.windows(2) {
        let ([ax, ay, aw], [bx, by, bw]) = (w[0], w[1]);
        let d = (bx - ax).hypot(by - ay);
        if d < 1e-3 { continue }
        let (nx, ny) = ((by - ay) / d, -(bx - ax) / d);
        let (aw, bw) = (aw / 2.0, bw / 2.0);
        b.move_to(ax + nx * aw, ay + ny * aw);
        b.line_to(bx + nx * bw, by + ny * bw);
        b.line_to(bx - nx * bw, by - ny * bw);
        b.line_to(ax - nx * aw, ay - ny * aw);
        b.close();
    }
    for p in &s.pts { disc(&mut b, p[0], p[1], (p[2] / 2.0).max(0.2)) }
    b.finish()
}
/// Same orientation as the quads above.
fn disc(b: &mut PathBuilder, x: f32, y: f32, r: f32) {
    let k = r * 0.552_284_8;
    b.move_to(x + r, y);
    b.cubic_to(x + r, y + k, x + k, y + r, x, y + r);
    b.cubic_to(x - k, y + r, x - r, y + k, x - r, y);
    b.cubic_to(x - r, y - k, x - k, y - r, x, y - r);
    b.cubic_to(x + k, y - r, x + r, y - k, x + r, y);
    b.close();
}

pub fn draw_vector(pm: &mut Pixmap, v: &Vector, palette: &[[u8; 4]], m: Mat) {
    for s in &v.strokes {
        let Some(p) = stroke_path(s) else { continue };
        let c = palette.get(s.style).copied().unwrap_or([255, 0, 255, 255]);
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        paint.set_color_rgba8(c[0], c[1], c[2], c[3]);
        let rule = if s.fill && !s.winding { FillRule::EvenOdd } else { FillRule::Winding };
        pm.fill_path(&p, &paint, rule, m.skia(), None);
    }
}

/// Draw one column into a target whose stage→pixel matrix is `view`.
fn draw_column(p: &Project, col: usize, frame: usize, view: Mat, pm: &mut Pixmap) {
    if let Some(v) = &p.columns[col].clip {
        let Some(r) = v.frame(p, frame) else { return };
        let obj = p.columns[col].obj;
        let (w, h) = v.fit(p.width, p.height);
        let t = view.mul(p.world(obj, frame as f32)).mul(Mat([w / r.w as f32, 0.0, 0.0, h / r.h as f32, -w / 2.0, -h / 2.0]));
        let paint = PixmapPaint { opacity: p.opacity(obj, frame as f32), quality: FilterQuality::Bilinear, ..Default::default() };
        if let Some((x, y, from)) = r.pixmap() { pm.draw_pixmap(x, y, from, &paint, t.skia(), None) }
        return;
    }
    let Some(d) = p.drawing(col, frame) else { return };
    let obj = p.columns[col].obj;
    let m = view.mul(p.world(obj, frame as f32));
    if m.factor() < 1e-4 { return }
    let op = p.opacity(obj, frame as f32);
    draw_drawing(d, &p.column_colors(col, frame), m, op, pm)
}

/// One drawing, its middle at the origin of `m`. Styles in `colors`.
fn draw_drawing(d: &Drawing, colors: &[[u8; 4]], m: Mat, op: f32, pm: &mut Pixmap) {
    match d {
        Drawing::Raster(r) => {
            let t = m.mul(Mat::translate(-(r.w as f32) / 2.0, -(r.h as f32) / 2.0));
            let paint = PixmapPaint { opacity: op, quality: FilterQuality::Bilinear, ..Default::default() };
            if let Some((x, y, from)) = r.pixmap() { pm.draw_pixmap(x, y, from, &paint, t.skia(), None) }
        }
        Drawing::Toonz(c) => {
            let t = m.mul(Mat::translate(-(c.w as f32) / 2.0, -(c.h as f32) / 2.0));
            let paint = PixmapPaint { opacity: op, quality: FilterQuality::Bilinear, ..Default::default() };
            if let Some((x, y, from)) = c.pixmap(colors) { pm.draw_pixmap(x, y, from.as_ref(), &paint, t.skia(), None) }
        }
        Drawing::Vector(v) if op >= 1.0 => draw_vector(pm, v, colors, m),
        Drawing::Vector(v) => {
            let mut tmp = blank(pm.width(), pm.height());
            draw_vector(&mut tmp, v, colors, m);
            let paint = PixmapPaint { opacity: op, ..Default::default() };
            pm.draw_pixmap(0, 0, tmp.as_ref(), &paint, Transform::identity(), None);
        }
    }
}

/// A drawing of an onion skin as the composite shows it: the layer it goes under, where it stands
/// on the stage, how opaque and in what colour.
#[derive(Clone, Copy, Debug)]
pub struct Skin { pub col: usize, pub obj: u32, pub frame: usize, pub m: Mat, pub opacity: f32, pub before: bool, pub tint: [u8; 3] }
fn draw_skin(p: &Project, s: &Skin, view: Mat, pm: &mut Pixmap) {
    let (Some(d), m) = (p.drawing(s.col, s.frame), view.mul(s.m)) else { return };
    if m.factor() < 1e-4 { return }
    draw_drawing(d, &p.column_colors(s.col, s.frame), m, 1.0, pm);
    let (o, light) = (s.opacity.clamp(0.0, 1.0), skin_light(s.opacity));
    for px in pm.data_mut().chunks_exact_mut(4).filter(|px| px[3] > 0) {
        let a = px[3] as u32;
        for c in 0..3 { px[c] = (tinted(px[c], s.tint[c], a) as f32 * light) as u8 }
        px[3] = (a as f32 * o) as u8;
    }
}
#[cfg(test)]
pub fn skin_picture(p: &Project, s: &Skin, view: Mat, w: u32, h: u32) -> Pixmap { let mut pm = blank(w, h); draw_skin(p, s, view, &mut pm); pm }
/// How strong the colours of an onion skin are for its opacity: brighter than it, as the viewer
/// draws a see-through picture on its own, so that it looks the same in the composite.
pub fn skin_light(opacity: f32) -> f32 { egui::Color32::from_white_alpha((opacity.clamp(0.0, 1.0) * 255.0) as u8).r() as f32 / 255.0 }
/// A premultiplied channel in the colour of an onion skin: two thirds of it, one third its own.
fn tinted(o: u8, t: u8, a: u32) -> u8 { ((o as u32 + 2 * t as u32 * a / 255) / 3) as u8 }

/// Run `f` with an evaluation context for one frame at the given scale.
pub fn with_ctx<R>(p: &Project, frame: usize, scale: f32, f: impl FnOnce(&mut Ctx) -> R) -> R { with_ctx_pad(p, frame, scale, 0.0, f) }
/// The graph evaluated over the camera frame and a margin of `pad` scene units all round it.
pub fn with_ctx_pad<R>(p: &Project, frame: usize, scale: f32, pad: f32, f: impl FnOnce(&mut Ctx) -> R) -> R { with_ctx_kept(p, frame, scale, pad, None, &[], f) }
/// The same, with node pictures kept in `store` from one render to the next, and `skins` under
/// their layers.
pub fn with_ctx_kept<R>(p: &Project, frame: usize, scale: f32, pad: f32, store: Option<&Mutex<Store>>, skins: &[Skin], f: impl FnOnce(&mut Ctx) -> R) -> R { ctx_in(p, frame, scale, pad, store, skins, true, f) }
/// `spread`: groups see through to what is below them (see `through`). Without it each makes its
/// own picture, which is the same with every mode as Normal.
#[allow(clippy::too_many_arguments)]
fn ctx_in<R>(p: &Project, frame: usize, scale: f32, pad: f32, store: Option<&Mutex<Store>>, skins: &[Skin], spread: bool, f: impl FnOnce(&mut Ctx) -> R) -> R {
    let pad = pad.max(0.0);
    let (w, h) = ((((p.width as f32 + 2.0 * pad) * scale) as u32).max(1), (((p.height as f32 + 2.0 * pad) * scale) as u32).max(1));
    let origin = [(w as f32 - p.width as f32 * scale) / 2.0, (h as f32 - p.height as f32 * scale) / 2.0];
    let view = Mat::translate(w as f32 / 2.0, h as f32 / 2.0)
        .mul(Mat::scale(scale))
        .mul(p.world(p.camera, frame as f32).inverse());
    let layer = |obj: u32| {
        let mut pm = blank(w, h);
        if let Some(c) = p.column_of(obj).filter(|c| p.columns[*c].visible) { draw_column(p, c, frame, view, &mut pm) }
        pm
    };
    let group = |g: u32| if p.group(g).is_some_and(|g| g.visible) { p.opacity(g, frame as f32) } else { 0.0 };
    // Everything `layer` draws with: the drawing (its content number changes with each edit),
    // the styles it is painted in, where it and the camera are, and how opaque it is.
    let layer_key = |obj: u32| -> u64 {
        use std::hash::{Hash, Hasher};
        let mut s = std::collections::hash_map::DefaultHasher::new();
        obj.hash(&mut s);
        view.0.map(f32::to_bits).hash(&mut s);
        if let Some(c) = p.column_of(obj).filter(|c| p.columns[*c].visible) {
            if let Some(v) = &p.columns[c].clip {
                (1u8, &v.path, v.start, v.w, v.h, frame, p.fps.to_bits()).hash(&mut s);
            } else if let Some(d) = p.drawing(c, frame) {
                (2u8, d.uid()).hash(&mut s);
                if !matches!(d, Drawing::Raster(_)) { p.column_colors(c, frame).hash(&mut s) }
            }
            p.world(obj, frame as f32).0.map(f32::to_bits).hash(&mut s);
            p.opacity(obj, frame as f32).to_bits().hash(&mut s);
        }
        s.finish()
    };
    let skin = |i: usize| {
        let mut pm = blank(w, h);
        draw_skin(p, &skins[i], view, &mut pm);
        pm
    };
    let skin_key = |i: usize| -> u64 {
        use std::hash::{Hash, Hasher};
        let k = &skins[i];
        let mut s = std::collections::hash_map::DefaultHasher::new();
        (view.0.map(f32::to_bits), k.m.0.map(f32::to_bits), k.opacity.to_bits(), k.tint).hash(&mut s);
        if let Some(d) = p.drawing(k.col, k.frame) {
            d.uid().hash(&mut s);
            if !matches!(d, Drawing::Raster(_)) { p.column_colors(k.col, k.frame).hash(&mut s) }
        }
        s.finish()
    };
    let spread = if spread { p.graph.spread_out(&group) } else { None };
    let graph = spread.as_ref().unwrap_or(&p.graph);
    let under = (!skins.is_empty()).then(|| crate::node_fx::Skins { joins: graph.joins(), layers: skins.iter().map(|s| s.obj).collect(), draw: &skin, key: &skin_key });
    f(&mut Ctx { graph, layer: &layer, group: &group, w, h, scale, frame: frame as f32, linear: p.profile == crate::model::Profile::Linear, origin, memo: HashMap::new(), layer_key: &layer_key, store, keys: HashMap::new(), skins: under.as_ref() })
}

/// The graph of `frame` as the viewer can mix it on the graphics card (see `Ctx::quick`).
pub fn quick(p: &Project, frame: usize, skip: bool, flat: bool, skins: &[Skin]) -> Option<Option<crate::node_fx::Quick>> { ctx_in(p, frame, 0.01, 0.0, None, skins, !flat, |c| c.quick(skip, flat)) }
/// Final composite through the node graph, in camera space.
pub fn render_frame(p: &Project, frame: usize, scale: f32, background: bool) -> Pixmap { render_region(p, frame, scale, background, 0.0) }
/// Most of the scene rendered past the frame, in scene units, for the edges to come out right.
fn reach(p: &Project, frame: usize) -> f32 { p.graph.reach(frame as f32).min(p.width.max(p.height) as f32 * 0.5) }
/// The composite over the camera frame and a margin of `pad` scene units round it. Effects see
/// what lies beyond, as far as they reach: a blur at the edge of the frame takes in what is
/// outside it instead of fading out. The background (the paper) covers the frame only.
pub fn render_region(p: &Project, frame: usize, scale: f32, background: bool, pad: f32) -> Pixmap { render_kept(p, frame, scale, background, pad, None) }
/// What `render_region` would give, as a number: equal numbers, equal pictures.
pub fn region_key(p: &Project, frame: usize, scale: f32, background: bool, pad: f32) -> u64 { skinned_key(p, frame, scale, background, pad, &[]) }
fn skinned_key(p: &Project, frame: usize, scale: f32, background: bool, pad: f32, skins: &[Skin]) -> u64 {
    use std::hash::{Hash, Hasher};
    let pad = pad.max(0.0);
    let k = with_ctx_kept(p, frame, scale, pad + reach(p, frame), None, skins, |c| c.output_key());
    let mut s = std::collections::hash_map::DefaultHasher::new();
    (k, background, pad.to_bits(), scale.to_bits(), p.width, p.height).hash(&mut s);
    if background { (p.background, p.profile == crate::model::Profile::Linear).hash(&mut s) }
    s.finish()
}
/// `render_region`, with node pictures kept in `store` from one render to the next.
pub fn render_kept(p: &Project, frame: usize, scale: f32, background: bool, pad: f32, store: Option<&Mutex<Store>>) -> Pixmap { render_skinned(p, frame, scale, background, pad, store, &[]) }
/// The same, with onion skins under their layers, for the viewer.
pub fn render_skinned(p: &Project, frame: usize, scale: f32, background: bool, pad: f32, store: Option<&Mutex<Store>>, skins: &[Skin]) -> Pixmap {
    let pad = pad.max(0.0);
    let extra = reach(p, frame);
    let full = with_ctx_kept(p, frame, scale, pad + extra, store, skins, |c| c.output());
    let (w, h) = ((((p.width as f32 + 2.0 * pad) * scale) as u32).max(1), (((p.height as f32 + 2.0 * pad) * scale) as u32).max(1));
    let out = if (full.width(), full.height()) == (w, h) { (*full).clone() } else {
        let mut o = blank(w, h);
        let (dx, dy) = ((full.width() as i32 - w as i32) / 2, (full.height() as i32 - h as i32) / 2);
        o.draw_pixmap(-dx, -dy, (*full).as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        o
    };
    if !background { return out }
    let mut pm = blank(w, h);
    let b = p.background;
    let paper = (p.width as f32 * scale, p.height as f32 * scale);
    let r = tiny_skia::Rect::from_xywh((w as f32 - paper.0) / 2.0, (h as f32 - paper.1) / 2.0, paper.0, paper.1);
    if pad <= 0.0 { pm.fill(tiny_skia::Color::from_rgba8(b[0], b[1], b[2], b[3])) }
    else if let Some(r) = r {
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(b[0], b[1], b[2], b[3]);
        pm.fill_rect(r, &paint, Transform::identity(), None);
    }
    if p.profile == crate::model::Profile::Linear { crate::node_fx::over_linear(&mut pm, &out, 0, 1.0) }
    else { pm.draw_pixmap(0, 0, out.as_ref(), &PixmapPaint::default(), Transform::identity(), None) }
    pm
}

/// A frame for a file or a video, with its transparency, or on the paper, even one that does not show.
pub fn render_out(p: &Project, frame: usize, scale: f32, alpha: bool) -> Pixmap {
    if alpha || p.background[3] == 255 { return render_frame(p, frame, scale, !alpha) }
    let mut p = p.clone();
    p.background[3] = 255;
    render_frame(&p, frame, scale, true)
}

pub fn image(pm: &Pixmap) -> ColorImage {
    ColorImage::from_rgba_premultiplied([pm.width() as usize, pm.height() as usize], pm.data())
}

/// A picture of a whole canvas from the part of it that is drawn, straight into what egui takes.
fn on_canvas(w: u32, h: u32, part: Option<(i32, i32, tiny_skia::PixmapRef)>) -> ColorImage {
    let mut o = ColorImage::new([w as usize, h as usize], egui::Color32::TRANSPARENT);
    if let Some((x, y, pm)) = part {
        let pw = pm.width() as usize;
        for (i, r) in pm.data().chunks_exact(pw * 4).enumerate() {
            let at = (y as usize + i) * w as usize + x as usize;
            for (o, c) in o.pixels[at..at + pw].iter_mut().zip(r.chunks_exact(4)) { *o = egui::Color32::from_rgba_premultiplied(c[0], c[1], c[2], c[3]) }
        }
    }
    o
}

/// Vector drawings are cached at stage resolution, like raster ones.
pub fn vector_pixmap(v: &Vector, p: &Project, pal: &[[u8; 4]]) -> Pixmap {
    let mut pm = blank(p.width, p.height);
    draw_vector(&mut pm, v, pal, Mat::translate(p.width as f32 / 2.0, p.height as f32 / 2.0));
    pm
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tint { None, Before, After }

/// The colours a drawing's texture is made with, as a number; 0 when it has its own.
fn inks(d: &Drawing, pal: &[[u8; 4]]) -> u64 {
    use std::hash::{Hash, Hasher};
    if matches!(d, Drawing::Raster(_)) { return 0 }
    let mut s = std::collections::hash_map::DefaultHasher::new();
    pal.hash(&mut s);
    s.finish()
}
/// Copies of one drawing kept in different colours.
const SHADES: usize = 8;

/// GPU textures keyed by drawing content. Virtual loop frames share their source's texture.
pub struct Textures {
    /// Keyed by drawing, tint, level of detail (0: full size, n: 1/2ⁿ, area-averaged) and the
    /// colours of its styles, which can change from frame to frame.
    map: HashMap<(u64, Tint, u8, u64), (Tex, u64)>,
    tick: u64,
    /// Every level's styles when the textures were made: drawings of palette levels show them.
    palettes: Vec<Vec<[u8; 4]>>,
    /// One texture per video layer, replaced as frames go by.
    video: HashMap<u32, (u64, Tex)>,
    /// Onion skin colours, previous and next.
    pub tints: [[u8; 3]; 2],
    used: [[u8; 3]; 2],
    /// Textures let go, held a few more passes (see `FxCache::grave`).
    grave: Vec<(u64, Tex)>,
}
impl Default for Textures {
    fn default() -> Self { Textures { map: HashMap::new(), video: HashMap::new(), tick: 0, palettes: vec![], tints: [[230, 60, 60], [60, 190, 80]], used: [[0; 3]; 2], grave: vec![] } }
}
impl Textures {
    pub fn begin(&mut self, p: &Project) {
        self.tick += 1;
        let t = self.tick;
        self.grave.retain(|(n, _)| t - n < 4);
        let same = self.palettes.len() == p.levels.len() && self.palettes.iter().zip(p.levels.values()).all(|(a, l)| *a == l.palette);
        if !same || self.used != self.tints {
            self.used = self.tints;
            // Vector and Toonz raster textures depend on style colours.
            self.palettes = p.levels.values().map(|l| l.palette.clone()).collect();
            let old: Vec<Tex> = self.map.drain().map(|e| e.1 .0).collect();
            self.grave.extend(old.into_iter().map(|h| (t, h)));
        }
        if self.map.len() > 64 {
            let gone: Vec<_> = self.map.iter().filter(|e| t - e.1 .1 >= 60).map(|e| *e.0).collect();
            for k in gone { if let Some(e) = self.map.remove(&k) { self.grave.push((t, e.0)) } }
        }
    }
    pub fn video(&mut self, ctx: &egui::Context, obj: u32, r: &crate::model::Raster) -> Tex {
        let img = || on_canvas(r.w, r.h, r.pixmap());
        if self.video.len() > 8 && !self.video.contains_key(&obj) {
            let t = self.tick;
            let old: Vec<Tex> = self.video.drain().map(|e| e.1 .1).collect();
            self.grave.extend(old.into_iter().map(|h| (t, h)));
        }
        let e = self.video.entry(obj).or_insert_with(|| (r.uid, Tex::load(ctx, "video", img(), TextureOptions::LINEAR)));
        let (tick, grave) = (self.tick, &mut self.grave);
        if e.0 != r.uid { e.0 = r.uid; e.1.set(ctx, img(), TextureOptions::LINEAR, |old| grave.push((tick, old))) }
        e.1.clone()
    }
    /// The texture to show a drawing with when one of its pixels covers `k` screen pixels.
    /// Shown smaller than 1:1, a full-size texture is only sampled here and there (the GPU
    /// textures have no mipmaps): thin anti-aliased lines break into stairs and shimmer. A copy
    /// averaged down to about the size it is shown at keeps them smooth.
    pub fn get_at(&mut self, ctx: &egui::Context, d: &Drawing, p: &Project, pal: &[[u8; 4]], tint: Tint, k: f32) -> Tex {
        let level = level_for(k);
        let tick = self.tick;
        let key = (d.uid(), tint, level, inks(d, pal));
        // A colour animated or being chosen makes a new copy each time: the oldest ones go.
        if key.3 != 0 && !self.map.contains_key(&key) {
            let mut old: Vec<_> = self.map.iter().filter(|(k, e)| (k.0, k.1, k.2) == (key.0, key.1, key.2) && e.1 < tick).map(|(k, e)| (e.1, *k)).collect();
            old.sort_by_key(|o| o.0);
            for (_, k) in old.iter().take((old.len() + 1).saturating_sub(SHADES)) { if let Some(e) = self.map.remove(k) { self.grave.push((tick, e.0)) } }
        }
        let e = self.map.entry(key).or_insert_with(|| {
            let mut img = match d {
                Drawing::Raster(r) => on_canvas(r.w, r.h, r.pixmap()),
                Drawing::Vector(v) => image(&vector_pixmap(v, p, pal)),
                Drawing::Toonz(c) => on_canvas(c.w, c.h, c.pixmap(pal).as_ref().map(|p| (p.0, p.1, p.2.as_ref()))),
            };
            let c = match tint { Tint::None => None, Tint::Before => Some(self.tints[0]), Tint::After => Some(self.tints[1]) };
            if let Some(c) = c {
                for px in &mut img.pixels {
                    let a = px.a() as u32;
                    *px = egui::Color32::from_rgba_premultiplied(tinted(px.r(), c[0], a), tinted(px.g(), c[1], a), tinted(px.b(), c[2], a), px.a());
                }
            }
            let img = if level > 0 { shrink(&img, level) } else { img };
            (Tex::load(ctx, "drawing", img, TextureOptions::LINEAR), tick)
        });
        e.1 = tick;
        e.0.clone()
    }
    /// Upload only the region a brush stroke touched.
    pub fn patch(&mut self, d: &Drawing, r: crate::brush_engine::Rect, palette: &[[u8; 4]]) {
        let (dw, dh) = match d { Drawing::Raster(ra) => (ra.w, ra.h), Drawing::Toonz(c) => (c.w, c.h), Drawing::Vector(_) => return };
        let src = |x: u32, y: u32| -> [u8; 4] {
            match d {
                Drawing::Raster(ra) => ra.at(x, y),
                Drawing::Toonz(c) => crate::raster_tools::Cm::color(c.px[(y * c.w + x) as usize], palette),
                Drawing::Vector(_) => [0; 4],
            }
        };
        let uid = d.uid();
        // Its copies in the colours of other frames no longer show it as it is.
        let ink = inks(d, palette);
        let stale: Vec<_> = self.map.keys().filter(|k| k.0 == uid && k.1 == Tint::None && k.3 != ink).copied().collect();
        for k in stale { if let Some(e) = self.map.remove(&k) { self.grave.push((self.tick, e.0)) } }
        for ((id, tint, level, _), (t, _)) in self.map.iter_mut() {
            if *id != uid || *tint != Tint::None { continue }
            let s = 1i32 << level;
            // Only the part inside both the drawing and its texture (a drawing resized since its
            // texture was made has a texture of the old size); an empty patch changes nothing.
            let [tw, th] = t.size();
            let (cw, ch) = (((dw as i32 + s - 1) / s).min(tw as i32), ((dh as i32 + s - 1) / s).min(th as i32));
            let (x0, y0) = ((r.x0.max(0) / s).min(cw), (r.y0.max(0) / s).min(ch));
            let (x1, y1) = (((r.x1 + s - 1) / s).clamp(0, cw), ((r.y1 + s - 1) / s).clamp(0, ch));
            if x1 <= x0 || y1 <= y0 { continue }
            let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
            let mut px = Vec::with_capacity(w * h * 4);
            for oy in y0..y1 {
                for ox in x0..x1 {
                    if s == 1 { px.extend(src(ox as u32, oy as u32)); continue }
                    // The average of the block this pixel stands for.
                    let (mut sum, mut n) = ([0u32; 4], 0u32);
                    for y in (oy * s) as u32..((oy + 1) * s).min(dh as i32) as u32 {
                        for x in (ox * s) as u32..((ox + 1) * s).min(dw as i32) as u32 {
                            let c = src(x, y);
                            for k in 0..4 { sum[k] += c[k] as u32 }
                            n += 1;
                        }
                    }
                    px.extend(sum.map(|v| ((v + n / 2) / n.max(1)) as u8));
                }
            }
            t.set_partial([x0 as usize, y0 as usize], ColorImage::from_rgba_premultiplied([w, h], &px), TextureOptions::LINEAR);
        }
    }
}

/// Level of detail for a drawing whose pixels each cover `k` screen pixels: the smallest copy
/// still at least as fine as the screen (a coarser one would show its pixels: halved at 70 %
/// zoom, each covered 1.4 screen pixels), never more than 1/32.
impl Textures {
    #[cfg(test)]
    pub fn sizes(&self) -> Vec<[usize; 2]> { self.map.values().map(|(t, _)| t.size()).collect() }
}
pub fn level_for(k: f32) -> u8 {
    if !k.is_finite() || k <= 0.0 { return 0 }
    // A hair of slack, so exactly 50 % still takes the half-size copy.
    ((1.0 / k).log2() + 1e-3).floor().clamp(0.0, 5.0) as u8
}
/// A premultiplied image averaged down by 2^level in each direction.
fn shrink(img: &ColorImage, level: u8) -> ColorImage {
    let s = 1usize << level;
    let [w, h] = img.size;
    let (ow, oh) = (w.div_ceil(s).max(1), h.div_ceil(s).max(1));
    let mut out = vec![egui::Color32::TRANSPARENT; ow * oh];
    use rayon::prelude::*;
    out.par_chunks_mut(ow).enumerate().for_each(|(oy, row)| {
        for (ox, o) in row.iter_mut().enumerate() {
            let (mut sum, mut n) = ([0u32; 4], 0u32);
            for y in oy * s..((oy + 1) * s).min(h) {
                for x in ox * s..((ox + 1) * s).min(w) {
                    let c = img.pixels[y * w + x].to_array();
                    for k in 0..4 { sum[k] += c[k] as u32 }
                    n += 1;
                }
            }
            let a = sum.map(|v| ((v + n / 2) / n.max(1)) as u8);
            *o = egui::Color32::from_rgba_premultiplied(a[0], a[1], a[2], a[3]);
        }
    });
    ColorImage { size: [ow, oh], pixels: out }
}

/// Composited frames shown by the viewer when the graph needs the CPU path.
///
/// While the scene plays, the frames of the play range are rendered ahead on other threads and
/// kept, as Tahoma2D loads its preview: playback waits for each frame the first time through,
/// then runs at full speed.
pub struct FxCache {
    project: Option<Arc<Project>>, scale: f32, paper: bool, frames: HashMap<usize, TextureHandle>, ahead: Option<Ahead>, draft: bool, pad: f32,
    /// Node pictures kept across frames and edits, shared with the threads rendering ahead.
    store: Arc<Mutex<Store>>,
    /// Finished frames by what they show: after an edit, the frames it did not touch show at
    /// once, without being rendered again.
    seen: HashMap<u64, TextureHandle>,
    /// Frames being rendered on other threads by what they will show, so the panels never
    /// wait for them. Each, once done, is kept for whatever asks for it, even after an edit or
    /// with two viewers asking in turn.
    jobs: HashMap<u64, Job>,
    /// The last frame rendered under the pen, by what it shows.
    drawn: Option<(u64, TextureHandle)>,
    /// What was shown last, and its margin: shown meanwhile.
    last: Option<(TextureHandle, f32)>,
    /// Textures let go, held two more passes: the GPU must not lose a texture still being
    /// drawn in the pass that lets it go (egui-wgpu destroys freed textures before it submits
    /// the pass that may still use them).
    grave: Vec<(u64, TextureHandle)>,
    pass: u64,
    born: u64,
    /// The frame shown, and the range being played: what is needed next is kept first.
    cur: usize,
    play: Option<(usize, usize)>,
    budget: f32,
    /// Playing with the resolution and margin set when playback started.
    held: bool,
    /// Effects on the graphics card for the frames kept.
    gpu: (bool, u64),
    /// Onion skins laid under their layers. `frames` holds the scene without them.
    skins: Vec<Skin>,
}
impl Default for FxCache {
    fn default() -> Self {
        FxCache { project: None, scale: 0.0, paper: false, frames: HashMap::new(), ahead: None, draft: false, pad: 0.0, store: Arc::default(), seen: HashMap::new(), jobs: HashMap::new(), drawn: None, last: None, grave: vec![], pass: 0, born: 0, cur: 0, play: None, budget: Self::BUDGET, held: false, gpu: (false, 0), skins: vec![] }
    }
}
struct Job { force: bool, born: u64, frame: usize, rx: std::sync::mpsc::Receiver<ColorImage>, cancel: Arc<std::sync::atomic::AtomicBool> }
impl Drop for Job {
    fn drop(&mut self) { self.cancel.store(true, std::sync::atomic::Ordering::Relaxed) }
}
/// `kept` shows the same frames as `p`. Where nodes sit and whether they show a preview does not
/// change a frame, so moving nodes about renders nothing again.
pub fn same_frames(kept: &mut Option<Arc<Project>>, p: &Project) -> bool {
    let Some(k) = kept else { return false };
    let (a, b) = (&k.graph.nodes, &p.graph.nodes);
    if a.len() != b.len() || a.iter().zip(b).any(|(a, b)| a.id != b.id) { return false }
    if k.graph.manual != p.graph.manual || a.iter().zip(b).any(|(a, b)| a.pos != b.pos || a.preview != b.preview || a.open != b.open) {
        let g = &mut Arc::make_mut(k).graph;
        g.manual = p.graph.manual;
        for (a, b) in g.nodes.iter_mut().zip(b) { (a.pos, a.preview, a.open) = (b.pos, b.preview, b.open) }
    }
    **k == *p
}
/// Frames being rendered on other threads.
struct Ahead { rx: std::sync::mpsc::Receiver<(usize, u64, ColorImage)>, cancel: Arc<std::sync::atomic::AtomicBool> }
impl Drop for Ahead {
    fn drop(&mut self) { self.cancel.store(true, std::sync::atomic::Ordering::Relaxed) }
}
impl FxCache {
    /// GPU memory for finished frames.
    const BUDGET: f32 = 512.0 * 1024.0 * 1024.0;
    /// Different pictures kept: as many as about 512 MB hold, frames showing the same
    /// picture (a drawing held over several) counting once.
    fn keep(&self, p: &Project) -> usize {
        let bytes = ((p.width as f32 + 2.0 * self.pad) * self.scale).max(1.0) * ((p.height as f32 + 2.0 * self.pad) * self.scale).max(1.0) * 4.0;
        ((self.budget / bytes) as usize).clamp(if cfg!(test) { 2 } else { 4 }, 600)
    }
    /// The highest resolution at which `frames` different pictures with a margin of `pad` all
    /// fit in memory: played at most at this, a whole play range stays loaded.
    pub fn fit(p: &Project, pad: f32, frames: usize) -> f32 {
        let area = (p.width as f32 + 2.0 * pad.max(0.0)) * (p.height as f32 + 2.0 * pad.max(0.0)) * 4.0 * frames.max(1) as f32;
        let s = (Self::BUDGET * 0.9 / area.max(1.0)).sqrt();
        // In steps, so the resolution does not change for nothing.
        ((s * 32.0).floor() / 32.0).max(1.0 / 32.0)
    }
    /// How many different pictures the frames of `range` show: a drawing held over several
    /// frames, unmoved, is one.
    pub fn distinct(p: &Project, range: (usize, usize)) -> usize {
        let keys: std::collections::HashSet<u64> = (range.0..=range.1.max(range.0)).map(|f| region_key(p, f, 1.0, false, 0.0)).collect();
        keys.len()
    }
    /// The onion skins of the frame asked for next.
    pub fn set_skins(&mut self, skins: Vec<Skin>) { self.skins = skins }
    /// Playback of `range`, or none: the frames played next are kept first.
    pub fn set_play(&mut self, range: Option<(usize, usize)>) { self.play = range }
    /// How soon frame `f` will be wanted again: 0 for the frame shown.
    fn soon(&self, f: usize) -> usize {
        match self.play {
            Some((a, b)) if (a..=b).contains(&f) && (a..=b).contains(&self.cur) => (f + (b - a + 1) - self.cur) % (b - a + 1),
            _ => 100_000 + f.abs_diff(self.cur),
        }
    }
    /// Room for one more picture, wanted for frame `f`: the picture wanted latest gives way
    /// (those of frames just played first while playing, those far away otherwise). False if
    /// the new one is itself the one wanted latest.
    fn room(&mut self, p: &Project, f: usize) -> bool {
        let keep = self.keep(p);
        while self.seen.len() >= keep {
            let mut when: HashMap<egui::TextureId, usize> = HashMap::new();
            for (g, t) in &self.frames { let s = self.soon(*g); when.entry(t.id()).and_modify(|w| *w = (*w).min(s)).or_insert(s); }
            let Some((&k, w)) = self.seen.iter().map(|(k, t)| (k, when.get(&t.id()).copied().unwrap_or(usize::MAX))).max_by_key(|e| e.1) else { break };
            if w <= self.soon(f) { return false }
            if let Some(t) = self.seen.remove(&k) {
                let id = t.id();
                let gone: Vec<usize> = self.frames.iter().filter(|e| e.1.id() == id).map(|e| *e.0).collect();
                for g in gone { if let Some(old) = self.frames.remove(&g) { self.bury([old]) } }
                self.bury([t]);
            }
        }
        true
    }
    /// The frame composited over the camera frame and `pad` scene units round it, and the
    /// margin of the picture given (one shown meanwhile may have another). Frames not ready
    /// are rendered on another thread; the last picture shows until they are.
    pub fn get(&mut self, ctx: &egui::Context, p: &Project, frame: usize, scale: f32, paper: bool, force: bool, pad: f32) -> Option<(TextureHandle, f32)> {
        // The GPU takes no texture larger than its limit (8192 pixels on most): a frame shown
        // with a wide margin round it is rendered at a lower resolution, just enough to fit.
        let most = ctx.input(|i| i.max_texture_side).max(256) as f32 - 2.0;
        let span = (p.width.max(p.height) as f32 + 2.0 * pad.max(0.0)).max(1.0);
        let scale = scale.min(most / span);
        // While a value is being dragged, frames are drafted at a low resolution so the panels
        // keep up; the full one follows as soon as the pointer is up.
        let editing = ctx.input(|i| i.pointer.any_down());
        self.pass = ctx.cumulative_pass_nr();
        let now = self.pass;
        self.grave.retain(|(n, _)| now <= n + 2);
        let gpu = (crate::gpu_fx::active().is_some(), crate::addons::generation());
        let changed = !same_frames(&mut self.project, p) || gpu != self.gpu;
        self.gpu = gpu;
        // Zooming while it plays changes the resolution and margin wanted at every step: all
        // the frames loaded would be rendered again each time. They are shown as they are,
        // larger or smaller, until playback stops.
        let (scale, paper, pad) = if self.held && self.play.is_some() && !force && !changed { (self.scale, self.paper, self.pad) } else { (scale, paper, pad) };
        if force || self.scale != scale || self.paper != paper || self.pad != pad || changed || (self.draft && !editing) {
            fxlog!("reset: force={force} scale {}->{scale} paper {}->{paper} pad {}->{pad} changed={changed} draft_end={} editing={editing} | frames={} seen={} jobs={}",
                self.scale, self.paper, self.pad, self.draft && !editing, self.frames.len(), self.seen.len(), self.jobs.len());
            self.clear_frames();
            self.ahead = None;
            self.draft = changed && editing && !force && self.project.is_some();
            self.project = if force { None } else { Some(Arc::new(p.clone())) };
            (self.scale, self.paper, self.pad) = (scale, paper, pad);
        }
        self.held = self.play.is_some() && !force;
        let scale = if self.draft { scale.min(0.25) } else { scale };
        self.cur = frame;
        self.collect(ctx, p);
        self.poll(ctx, p);
        let bare = self.skins.is_empty();
        if let Some(t) = self.frames.get(&frame).filter(|_| bare) { fxlog!("f{frame}: ready (id {:?})", t.id()); return self.show(t.clone(), pad) }
        let t0 = web_time::Instant::now();
        let key = skinned_key(p, frame, scale, paper, pad, &self.skins);
        let kt = t0.elapsed().as_secs_f32() * 1000.0;
        if let Some(t) = self.done(key, force) { fxlog!("f{frame}: same picture as before, key {key:016x} ({kt:.1} ms to tell)"); if bare { self.frames.insert(frame, t.clone()); } return self.show(t, pad) }
        if !self.jobs.contains_key(&key) {
            // At most three at a time: the oldest, no longer asked for, gives way.
            while self.jobs.len() >= 3 {
                let Some(&old) = self.jobs.iter().min_by_key(|j| j.1.born).map(|j| j.0) else { break };
                self.jobs.remove(&old);
            }
            let scene = match (&self.project, force) { (Some(s), false) => s.clone(), _ => Arc::new(p.clone()) };
            // The live drawing may change under the pen without a new content number: nothing
            // of it is kept.
            let store = (!force).then(|| self.store.clone());
            let (tx, rx) = std::sync::mpsc::channel();
            let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (stop, skins) = (cancel.clone(), self.skins.clone());
            let ctx2 = ctx.clone();
            crate::web::spawn(move || {
                if stop.load(std::sync::atomic::Ordering::Relaxed) { return }
                let t = web_time::Instant::now();
                let img = image(&render_skinned(&scene, frame, scale, paper, pad, store.as_deref(), &skins));
                fxlog!("f{frame}: rendered in {:.0} ms ({}x{})", t.elapsed().as_secs_f32() * 1000.0, img.size[0], img.size[1]);
                if tx.send(img).is_ok() { ctx2.request_repaint() }
            });
            self.born += 1;
            fxlog!("f{frame}: render started, key {key:016x}, scale {scale}, pad {pad}, force={force} ({kt:.1} ms for the key), jobs now {}", self.jobs.len() + 1);
            self.jobs.insert(key, Job { force, born: self.born, frame, rx, cancel });
        }
        // A short wait: quick frames show at once, slow ones never hold the panels up.
        let wait = if cfg!(test) { std::time::Duration::from_secs(600) } else { std::time::Duration::from_millis(12) };
        // In a browser the work is already done, and this wait would ask a clock that is not there.
        #[cfg(target_arch = "wasm32")]
        let got = { let _ = wait; self.jobs.get(&key).map(|j| j.rx.try_recv().map_err(|e| if e == std::sync::mpsc::TryRecvError::Empty { std::sync::mpsc::RecvTimeoutError::Timeout } else { std::sync::mpsc::RecvTimeoutError::Disconnected })) };
        #[cfg(not(target_arch = "wasm32"))]
        let got = self.jobs.get(&key).map(|j| j.rx.recv_timeout(wait));
        match got {
            Some(Ok(img)) => {
                self.finish(ctx, p, key, img);
                match self.done(key, force) {
                    Some(t) => { if bare { self.frames.insert(frame, t.clone()); } self.show(t, pad) }
                    None => self.last.clone(),
                }
            }
            Some(Err(std::sync::mpsc::RecvTimeoutError::Disconnected)) => { fxlog!("f{frame}: render lost"); self.jobs.remove(&key); self.last.clone() }
            _ => { fxlog!("f{frame}: not ready, showing the last picture ({})", if self.last.is_some() { "there is one" } else { "NONE" }); ctx.request_repaint_after(std::time::Duration::from_millis(15)); self.last.clone() }
        }
    }
    /// A finished frame showing `key`: one rendered under the pen only while drawing.
    fn done(&self, key: u64, force: bool) -> Option<TextureHandle> {
        if force { self.drawn.as_ref().filter(|d| d.0 == key).map(|d| d.1.clone()) } else { self.seen.get(&key).cloned() }
    }
    /// A job's picture is in: kept by what it shows.
    fn finish(&mut self, ctx: &egui::Context, p: &Project, key: u64, img: ColorImage) {
        let Some(j) = self.jobs.remove(&key) else { return };
        fxlog!("job {key:016x} in, jobs left {}, pictures kept {} of {}", self.jobs.len(), self.seen.len(), self.keep(p));
        if j.force {
            let t = ctx.load_texture("fx", img, TextureOptions::LINEAR);
            if let Some(old) = self.drawn.replace((key, t)) { self.bury([old.1]) }
        } else if !self.seen.contains_key(&key) && (j.frame == self.cur || self.room(p, j.frame)) {
            // The frame shown always gets in, past the budget if it must.
            if j.frame == self.cur { self.room(p, j.frame); }
            let t = ctx.load_texture("fx", img, TextureOptions::LINEAR);
            self.seen.insert(key, t);
        }
    }
    /// Take in the jobs done meanwhile, whatever frame was asked for since.
    fn poll(&mut self, ctx: &egui::Context, p: &Project) {
        let mut done = vec![];
        let mut gone = vec![];
        for (k, j) in &self.jobs {
            match j.rx.try_recv() {
                Ok(img) => done.push((*k, img)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => gone.push(*k),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        for k in gone { fxlog!("job {k:016x} lost"); self.jobs.remove(&k); }
        for (k, img) in done { self.finish(ctx, p, k, img) }
    }
    fn show(&mut self, t: TextureHandle, pad: f32) -> Option<(TextureHandle, f32)> {
        if let Some((old, _)) = self.last.replace((t, pad)) { self.bury([old]) }
        self.last.clone()
    }
    #[cfg(test)]
    pub fn pictures(&self) -> usize { self.seen.len() }
    #[cfg(test)]
    pub fn with_budget(bytes: f32) -> Self { FxCache { budget: bytes, ..Default::default() } }
    fn clear_frames(&mut self) {
        let old: Vec<TextureHandle> = self.frames.drain().map(|e| e.1).collect();
        self.bury(old);
    }
    fn bury(&mut self, t: impl IntoIterator<Item = TextureHandle>) {
        let now = self.pass;
        self.grave.extend(t.into_iter().map(|t| (now, t)));
    }
    /// Frames are being rendered.
    pub fn loading(&self) -> bool { self.ahead.is_some() || !self.jobs.is_empty() }
    /// Frame `f` is ready to show.
    pub fn has(&self, f: usize) -> bool { self.frames.contains_key(&f) }
    /// The frames ready to show.
    pub fn ready(&self) -> impl Iterator<Item = usize> + '_ { self.frames.keys().copied() }
    /// Take in what the threads have rendered.
    fn collect(&mut self, ctx: &egui::Context, p: &Project) {
        let mut done = false;
        let mut got = vec![];
        if let Some(a) = &self.ahead {
            loop {
                match a.rx.try_recv() {
                    Ok(r) => got.push(r),
                    Err(std::sync::mpsc::TryRecvError::Empty) => { ctx.request_repaint(); break }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => { done = true; break }
                }
            }
        }
        for (f, key, img) in got {
            if let Some(t) = self.seen.get(&key).cloned() { self.frames.insert(f, t); continue }
            if !self.room(p, f) { fxlog!("ahead: f{f} not kept: wanted later than all {} kept", self.seen.len()); continue }
            let t = ctx.load_texture("fx", img, TextureOptions::LINEAR);
            self.seen.insert(key, t.clone());
            self.frames.insert(f, t);
        }
        if done { fxlog!("ahead: all done, frames {}, pictures {} of {}", self.frames.len(), self.seen.len(), self.keep(p)); self.ahead = None }
    }
    /// Render the frames of `range` not ready yet, from `from` on and round, on other threads.
    /// Call after `get` for the same scene.
    pub fn load_ahead(&mut self, p: &Project, from: usize, range: (usize, usize)) {
        if self.ahead.is_some() || self.draft { return }
        let Some(scene) = self.project.clone() else { return };
        let (a, b) = (range.0, range.1.max(range.0));
        let from = from.clamp(a, b);
        // As many new pictures as fit beside the frame shown: those of frames just played give
        // way as they come in.
        let room = self.keep(p).saturating_sub(1);
        let (scale, paper, pad) = (self.scale, self.paper, self.pad);
        let mut todo: Vec<(usize, u64)> = vec![];
        let mut wanted = 0;
        let missing: Vec<usize> = (from..=b).chain(a..from).collect();
        for f in missing {
            if wanted >= room { break }
            if let Some(t) = self.frames.get(&f) { if self.seen.values().any(|s| s.id() == t.id()) { wanted += 1 } continue }
            // Frames showing what another one already did need no rendering.
            let key = region_key(p, f, scale, paper, pad);
            if todo.iter().any(|t| t.1 == key) { continue }
            match self.seen.get(&key) {
                Some(t) => { self.frames.insert(f, t.clone()); wanted += 1 }
                None if self.jobs.contains_key(&key) => wanted += 1,
                None => { todo.push((f, key)); wanted += 1 }
            }
        }
        fxlog!("ahead: from f{from} in {a}..={b}, room {room}, to render {:?}", todo.iter().map(|t| t.0).collect::<Vec<_>>());
        if todo.is_empty() { return }
        // No threads in a browser: one frame at a time, or the page would stand still for them all.
        if cfg!(target_arch = "wasm32") { todo.truncate(1) }
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let next = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let todo = Arc::new(todo);
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).saturating_sub(1).clamp(1, 4);
        for _ in 0..threads {
            let (tx, cancel, next, todo, scene, store) = (tx.clone(), cancel.clone(), next.clone(), todo.clone(), scene.clone(), self.store.clone());
            crate::web::spawn(move || {
                use std::sync::atomic::Ordering::Relaxed;
                // In order, so playback finds the next frame first.
                while !cancel.load(Relaxed) {
                    let Some(&(f, key)) = todo.get(next.fetch_add(1, Relaxed)) else { break };
                    let t = web_time::Instant::now();
                    let img = image(&render_kept(&scene, f, scale, paper, pad, Some(&store)));
                    fxlog!("ahead: f{f} rendered in {:.0} ms", t.elapsed().as_secs_f32() * 1000.0);
                    if tx.send((f, key, img)).is_err() { break }
                }
            });
        }
        self.ahead = Some(Ahead { rx, cancel });
    }
    #[cfg(test)]
    pub fn kept(&self) -> usize { lock(&self.store).len() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    fn filled() -> Project {
        let mut p = Project::new();
        p.width = 40;
        p.height = 40;
        let r = p.ensure_drawing(0, 0, false).unwrap().edit_raster().unwrap();
        r.px.edit().chunks_exact_mut(4).for_each(|c| c.copy_from_slice(&[255, 0, 0, 255]));
        p
    }
    fn px(pm: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        let c = pm.pixel(x, y).unwrap();
        [c.red(), c.green(), c.blue(), c.alpha()]
    }
    #[test]
    fn animated_position_moves_layer() {
        let mut p = filled();
        let o = p.columns[0].obj;
        p.object_mut(o).unwrap().channels[POS_X].set_key(0.0, 0.0);
        p.object_mut(o).unwrap().channels[POS_X].set_key(10.0, 20.0);
        assert_eq!(px(&render_frame(&p, 0, 1.0, true), 5, 20), [255, 0, 0, 255]);
        assert_eq!(px(&render_frame(&p, 10, 1.0, true), 5, 20), [255, 255, 255, 255]);
        assert_eq!(px(&render_frame(&p, 10, 1.0, true), 35, 20), [255, 0, 0, 255]);
    }
    #[test]
    fn camera_moves_opposite_and_opacity_applies() {
        let mut p = filled();
        let c = p.camera;
        p.object_mut(c).unwrap().channels[POS_X].default = 20.0;
        let f = render_frame(&p, 0, 1.0, true);
        assert_eq!(px(&f, 5, 20), [255, 0, 0, 255]);
        assert_eq!(px(&f, 35, 20), [255, 255, 255, 255]);
        let o = p.columns[0].obj;
        p.object_mut(o).unwrap().channels[OPACITY].default = 50.0;
        assert!((px(&render_frame(&p, 0, 1.0, true), 5, 20)[1] as i32 - 128).abs() < 3);
    }
    #[test]
    fn vector_overlaps_stay_filled() {
        let mut p = Project::new();
        p.width = 40;
        p.height = 40;
        let c = p.add_column(LevelKind::Vector);
        let v = p.ensure_drawing(c, 0, false).unwrap().edit_vector().unwrap();
        v.strokes.push(VStroke::line(vec![[-15.0, 0.0, 8.0], [0.0, 0.0, 8.0], [15.0, 0.0, 8.0], [0.0, 1.0, 8.0]], 2));
        let f = render_frame(&p, 0, 1.0, false);
        for x in 8..32 { assert_eq!(px(&f, x, 20)[3], 255, "hole at {x}") }
        assert_eq!(px(&f, 20, 35)[3], 0);
    }
    #[test]
    fn moving_nodes_keeps_the_composited_frames() {
        let mut p = filled();
        let mut kept = Some(Arc::new(p.clone()));
        p.graph.nodes[0].pos[0] += 50.0;
        p.graph.nodes[0].preview = !p.graph.nodes[0].preview;
        assert!(same_frames(&mut kept, &p), "where a node sits changes no frame");
        let o = p.columns[0].obj;
        p.object_mut(o).unwrap().channels[OPACITY].default = 50.0;
        assert!(!same_frames(&mut kept, &p));
        assert!(!same_frames(&mut None, &p));
    }
    #[test]
    fn effects_apply_to_the_level_outside_the_camera_frame() {
        use crate::node_fx::Kind;
        let mut p = filled();
        let o = p.columns[0].obj;
        // The layer moved right out of the frame, to its right.
        p.object_mut(o).unwrap().channels[POS_X].default = 40.0;
        p.graph.add_fx(o, Kind::Invert).unwrap();
        assert_eq!(px(&render_frame(&p, 0, 1.0, false), 20, 20)[3], 0, "nothing inside the frame");
        let r = render_region(&p, 0, 1.0, true, 40.0);
        assert_eq!((r.width(), r.height()), (120, 120));
        assert_eq!(px(&r, 100, 60), [0, 255, 255, 255], "beyond the frame, with its effect");
        assert_eq!(px(&r, 100, 20)[3], 0, "the paper covers the frame only");
        assert_eq!(px(&r, 60, 60), [255, 255, 255, 255]);
    }
    #[test]
    fn generated_images_are_the_size_of_the_canvas() {
        use crate::node_fx::Kind;
        for k in [Kind::NoiseTex, Kind::Solid] {
            let mut p = Project::new();
            (p.width, p.height) = (40, 30);
            let out = p.graph.output().unwrap();
            let n = p.graph.add(k, [0.0; 2]);
            p.graph.links.retain(|l| l.to != out);
            assert!(p.graph.connect(n, 0, out, 0));
            let r = render_region(&p, 0, 1.0, false, 20.0);
            assert_eq!((r.width(), r.height()), (80, 70));
            assert!(px(&r, 40, 35)[3] > 0, "{k:?} fills the canvas");
            for (x, y) in [(5, 35), (75, 35), (40, 5), (40, 65), (19, 19), (60, 50)] { assert_eq!(px(&r, x, y)[3], 0, "{k:?} at {x},{y}: outside the canvas") }
            assert!(k == Kind::NoiseTex || px(&r, 20, 20)[3] > 0 && px(&r, 59, 49)[3] > 0, "{k:?}: both corners in");
            let f = render_frame(&p, 0, 1.0, false);
            assert_eq!((f.width(), f.height()), (40, 30));
            assert!(f.pixels().iter().all(|c| c.alpha() > 0) || k == Kind::NoiseTex, "{k:?}: the whole canvas, as before");
        }
    }
    #[test]
    fn held_drawings_are_rendered_once_and_frames_found_by_what_they_show() {
        use crate::node_fx::Kind;
        let mut p = filled();
        let o = p.columns[0].obj;
        p.graph.add_fx(o, Kind::Gaussian).unwrap();
        // The drawing held over the following frames; frame 3 moves it.
        assert!(p.drawing(0, 2).is_some_and(|d| d.uid() == p.drawing(0, 0).unwrap().uid()));
        p.object_mut(o).unwrap().channels[POS_X].set_key(2.0, 0.0);
        p.object_mut(o).unwrap().channels[POS_X].set_key(3.0, 10.0);
        let k: Vec<u64> = (0..4).map(|f| region_key(&p, f, 1.0, true, 0.0)).collect();
        assert_eq!(k[0], k[1]);
        assert_eq!(k[1], k[2]);
        assert_ne!(k[2], k[3]);
        let store = Mutex::new(Store::default());
        let a = render_kept(&p, 0, 1.0, true, 0.0, Some(&store));
        let n = lock(&store).len();
        let b = render_kept(&p, 1, 1.0, true, 0.0, Some(&store));
        assert_eq!(lock(&store).len(), n, "nothing new to keep");
        assert_eq!(a.data(), b.data());
        assert_eq!(a.data(), render_frame(&p, 0, 1.0, true).data(), "the same as without keeping");
        let c = render_kept(&p, 3, 1.0, true, 0.0, Some(&store));
        assert_eq!(c.data(), render_frame(&p, 3, 1.0, true).data());
    }
    #[test]
    fn the_viewer_never_asks_the_gpu_for_a_texture_past_its_limit() {
        let mut p = filled();
        (p.width, p.height) = (1920, 1080);
        let ctx = egui::Context::default();
        let mut fx = FxCache::default();
        let mut out = None;
        let _ = ctx.run(egui::RawInput { max_texture_side: Some(2048), ..Default::default() }, |ctx| {
            out = fx.get(ctx, &p, 0, 1.0, true, false, 1400.0);
        });
        let (t, pad) = out.expect("a picture");
        assert_eq!(pad, 1400.0);
        assert!(t.size()[0] <= 2048 && t.size()[1] <= 2048, "{:?}", t.size());
        assert!(t.size()[0] > 1500, "as large as it can be: {:?}", t.size());
    }
    #[test]
    fn frames_changed_by_keyframes_are_all_rendered() {
        use crate::node_fx::Kind;
        let mut p = filled();
        (p.width, p.height) = (60, 40);
        let o = p.columns[0].obj;
        let b = p.graph.add_fx(o, Kind::Gaussian).unwrap();
        // The blur's size, keyed.
        p.graph.node_mut(b).unwrap().params[0].set_key(0.0, 0.0);
        p.graph.node_mut(b).unwrap().params[0].set_key(4.0, 8.0);
        let k: Vec<u64> = (0..6).map(|f| region_key(&p, f, 1.0, true, 0.0)).collect();
        assert!(k[0] != k[1] && k[1] != k[2] && k[3] != k[4], "{k:?}");
        assert_eq!(k[4], k[5], "held after the last key");
        // The camera, keyed, and the layer's opacity.
        let mut q = filled();
        let cam = q.camera;
        q.object_mut(cam).unwrap().channels[POS_X].set_key(0.0, 0.0);
        q.object_mut(cam).unwrap().channels[POS_X].set_key(3.0, 9.0);
        q.graph.add_fx(q.columns[0].obj, Kind::Invert).unwrap();
        assert_ne!(region_key(&q, 1, 1.0, true, 0.0), region_key(&q, 2, 1.0, true, 0.0));
        let lo = q.columns[0].obj;
        q.object_mut(cam).unwrap().channels[POS_X].keys.clear();
        q.object_mut(lo).unwrap().channels[OPACITY].set_key(0.0, 100.0);
        q.object_mut(lo).unwrap().channels[OPACITY].set_key(2.0, 20.0);
        assert_ne!(region_key(&q, 0, 1.0, true, 0.0), region_key(&q, 1, 1.0, true, 0.0));
        // Played through the viewer, every frame comes out as it renders alone, kept nodes or not.
        let ctx = egui::Context::default();
        let mut fx = FxCache::default();
        let store_free: Vec<Vec<u8>> = (0..6).map(|f| render_region(&p, f, 1.0, true, 0.0).data().to_vec()).collect();
        let shown: Vec<_> = (0..6).map(|f| { let mut t = None; let _ = ctx.run(Default::default(), |ctx| t = fx.get(ctx, &p, f, 1.0, true, false, 0.0)); t.unwrap().0.id() }).collect();
        assert!(shown[0] != shown[1] && shown[1] != shown[2] && shown[3] != shown[4]);
        assert_eq!(shown[4], shown[5]);
        assert!(!fx.loading(), "nothing left loading once the frames are in");
        let store = Mutex::new(Store::default());
        for f in [0, 2, 1, 4, 3, 5, 2] { assert_eq!(render_kept(&p, f, 1.0, true, 0.0, Some(&store)).data(), &store_free[f][..], "frame {f}") }
    }
    /// A scene of `n` frames, each with its own drawing, blurred.
    fn reel(n: usize) -> Project {
        let mut p = filled();
        for f in 1..n { p.ensure_drawing(0, f, true).unwrap().edit_raster().unwrap().px.edit().chunks_exact_mut(4).for_each(|c| c.copy_from_slice(&[255 - (f * 5) as u8, f as u8, 0, 255])); }
        p.graph.add_fx(p.columns[0].obj, crate::node_fx::Kind::Gaussian).unwrap();
        p
    }
    /// Plays `frames` through the viewer as the app does, waiting for each frame to be ready.
    fn play(fx: &mut FxCache, ctx: &egui::Context, p: &Project, frames: impl Iterator<Item = usize>, range: (usize, usize)) {
        for f in frames {
            let t0 = web_time::Instant::now();
            loop {
                let _ = ctx.run(Default::default(), |ctx| { fx.set_play(Some(range)); fx.get(ctx, p, f, 1.0, true, false, 0.0); fx.load_ahead(p, f, range); });
                if fx.has(f) { break }
                assert!(t0.elapsed().as_secs() < 20, "f{f} never came");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
    }
    #[test]
    fn a_blend_mode_pointed_at_is_shown_and_nothing_changes() {
        let mut p = filled();
        let top = p.add_column(crate::model::LevelKind::Raster);
        p.ensure_drawing(top, 0, false).unwrap().edit_raster().unwrap().px.edit().chunks_exact_mut(4).for_each(|c| c.copy_from_slice(&[0, 0, 255, 255]));
        let obj = p.columns[top].obj;
        let before = p.clone();
        let tried = crate::canvas::with_blend(&p, crate::canvas::BlendTry::Layer(obj, 1));
        assert!(p == before, "the scene itself untouched");
        // Blue multiplied over red: black.
        assert_eq!(px(&render_frame(&tried, 0, 1.0, true), 20, 20), [0, 0, 0, 255]);
        assert_eq!(px(&render_frame(&p, 0, 1.0, true), 20, 20), [0, 0, 255, 255]);
    }
    #[test]
    fn the_mode_under_the_pointer_in_a_blend_list_is_told() {
        let ctx = egui::Context::default();
        let mut rows = vec![];
        let run = |ev: Vec<egui::Event>| {
            let mut out = (None, None);
            let _ = ctx.run(egui::RawInput { events: ev, ..Default::default() }, |ctx| { egui::CentralPanel::default().show(ctx, |ui| {
                let picked = crate::canvas::blend_list(ui, Some(0));
                out = (picked, crate::canvas::hovered_blend(ui));
            }); });
            out
        };
        let _ = run(vec![]);
        // Where the rows are: the list starts at the top, one row about 18 points high.
        for y in (8..400).step_by(6) {
            let (_, over) = run(vec![egui::Event::PointerMoved(egui::pos2(30.0, y as f32))]);
            if let Some(i) = over { if rows.last() != Some(&i) { rows.push(i) } }
        }
        let order: Vec<usize> = crate::node_fx::BLEND_GROUPS.iter().flat_map(|g| g.iter().copied()).collect();
        assert_eq!(rows, order, "each mode told in turn as the pointer goes down the list");
        assert_eq!(run(vec![egui::Event::PointerMoved(egui::pos2(900.0, 900.0))]).1, None, "nothing once it leaves");
    }
    #[test]
    fn a_blend_mode_pointed_at_lasts_while_it_is_pointed_at() {
        let ctx = egui::Context::default();
        let t = crate::canvas::BlendTry::Node(3, 2);
        let pass = |point: bool| {
            let mut seen = None;
            let _ = ctx.run(egui::RawInput::default(), |ctx| { egui::CentralPanel::default().show(ctx, |ui| {
                // What shows it is drawn before the list.
                seen = crate::canvas::blend_tried(ui.ctx());
                if point { crate::canvas::try_blend(ui, t) }
            }); });
            seen
        };
        assert_eq!(pass(true), None);
        assert_eq!(pass(true), Some(t), "shown while pointed at");
        assert_eq!(pass(true), Some(t));
        assert_eq!(pass(false), Some(t), "the pass right after still sees it");
        let _ = pass(false);
        assert_eq!(pass(false), None, "gone once the pointer has left the list");
    }
    #[test]
    fn a_play_range_that_fits_stays_loaded() {
        let p = reel(12);
        let ctx = egui::Context::default();
        let mut fx = FxCache::default();
        play(&mut fx, &ctx, &p, 0..12, (0, 11));
        // Let what is rendering ahead come in.
        let t0 = web_time::Instant::now();
        while fx.loading() && t0.elapsed().as_secs() < 20 { let _ = ctx.run(Default::default(), |ctx| { fx.get(ctx, &p, 11, 1.0, true, false, 0.0); }); std::thread::sleep(std::time::Duration::from_millis(2)) }
        assert!((0..12).all(|f| fx.has(f)), "every frame still there");
        assert_eq!(fx.pictures(), 12);
    }
    #[test]
    fn playing_past_the_budget_lets_go_of_the_frames_just_played() {
        let p = reel(12);
        let ctx = egui::Context::default();
        // Room for 5 different pictures only.
        let mut fx = FxCache::with_budget(40.0 * 40.0 * 4.0 * 5.5);
        play(&mut fx, &ctx, &p, 0..12, (0, 11));
        assert!(fx.pictures() <= 5, "within the budget: {}", fx.pictures());
        assert!(fx.has(11), "the frame shown is kept");
        // What is rendered ahead comes in: the frames played next, past the loop's end.
        let t0 = web_time::Instant::now();
        while fx.loading() && t0.elapsed().as_secs() < 20 { let _ = ctx.run(Default::default(), |ctx| { fx.set_play(Some((0, 11))); fx.get(ctx, &p, 11, 1.0, true, false, 0.0); }); std::thread::sleep(std::time::Duration::from_millis(2)) }
        let kept: Vec<usize> = (0..12).filter(|f| fx.has(*f)).collect();
        assert!(fx.has(0) && fx.has(1) && fx.has(2), "the frames played next are ready: {kept:?}");
        assert!(fx.pictures() <= 5 && kept.len() <= 5, "still within the budget: {kept:?}");
        // Frames showing the same picture count once.
        let mut q = filled();
        q.graph.add_fx(q.columns[0].obj, crate::node_fx::Kind::Gaussian).unwrap();
        let mut fx = FxCache::with_budget(40.0 * 40.0 * 4.0 * 2.5);
        play(&mut fx, &ctx, &q, 0..12, (0, 11));
        assert!((0..12).all(|f| fx.has(f)) && fx.pictures() == 1, "a drawing held over the whole range is one picture");
    }
    #[test]
    fn zooming_while_it_plays_keeps_the_frames_loaded() {
        let p = reel(8);
        let ctx = egui::Context::default();
        let mut fx = FxCache::default();
        play(&mut fx, &ctx, &p, 0..8, (0, 7));
        let t0 = web_time::Instant::now();
        while fx.loading() && t0.elapsed().as_secs() < 20 { let _ = ctx.run(Default::default(), |ctx| { fx.set_play(Some((0, 7))); fx.get(ctx, &p, 7, 1.0, true, false, 0.0); }); std::thread::sleep(std::time::Duration::from_millis(2)) }
        assert!((0..8).all(|f| fx.has(f)));
        // Zoomed out step by step as it plays: another resolution and margin wanted each time.
        for (f, (s, pad)) in [(0.5, 10.0), (0.5, 20.0), (0.25, 30.0)].into_iter().enumerate() {
            let mut got = None;
            let _ = ctx.run(Default::default(), |ctx| { fx.set_play(Some((0, 7))); got = fx.get(ctx, &p, f, s, true, false, pad); });
            assert_eq!(got.unwrap().1, 0.0, "shown as loaded");
            assert!((0..8).all(|f| fx.has(f)), "nothing rendered again");
        }
        // Stopped, the view gets what it asks for.
        let mut got = None;
        let _ = ctx.run(Default::default(), |ctx| { fx.set_play(None); got = fx.get(ctx, &p, 2, 0.5, true, false, 30.0); });
        assert_eq!(got.unwrap().1, 30.0);
    }
    #[test]
    fn the_play_resolution_fits_the_whole_range_in_memory() {
        let mut p = Project::new();
        (p.width, p.height) = (3840, 2160);
        let s = FxCache::fit(&p, 2400.0, 48);
        let bytes = (3840.0 + 4800.0) * s * (2160.0 + 4800.0) * s * 4.0 * 48.0;
        assert!(bytes <= FxCache::BUDGET && s > 0.15, "{s}");
        assert!(FxCache::fit(&p, 0.0, 12) >= 1.0, "a short range at full size");
        let q = reel(6);
        assert_eq!(FxCache::distinct(&q, (0, 5)), 6);
        assert_eq!(FxCache::distinct(&filled(), (0, 9)), 1, "held over the range");
    }
    #[test]
    fn an_edit_renders_only_the_frames_it_changes() {
        let mut p = filled();
        // A drawing of its own on each frame, each a different red.
        for f in 1..4 { p.ensure_drawing(0, f, true).unwrap().edit_raster().unwrap().px.edit().chunks_exact_mut(4).for_each(|c| c.copy_from_slice(&[255 - f as u8 * 40, 0, 0, 255])); }
        p.graph.add_fx(p.columns[0].obj, crate::node_fx::Kind::Gaussian).unwrap();
        let ctx = egui::Context::default();
        let mut fx = FxCache::default();
        let mut get = |p: &Project, f: usize| { let mut t = None; let _ = ctx.run(Default::default(), |ctx| t = fx.get(ctx, p, f, 1.0, true, false, 0.0)); (t.unwrap().0.id(), fx.kept()) };
        let before: Vec<_> = (0..4).map(|f| get(&p, f).0).collect();
        // Frame 2 painted on: frames 0, 1 and 3 come back as they were.
        p.drawing_mut(0, 2).unwrap().edit_raster().unwrap().px[0] = 9;
        let after: Vec<_> = (0..4).map(|f| get(&p, f).0).collect();
        assert_eq!((after[0], after[1], after[3]), (before[0], before[1], before[3]));
        assert_ne!(after[2], before[2]);
    }
    #[test]
    fn a_blur_at_the_frame_edge_takes_in_what_is_beyond_it() {
        use crate::node_fx::Kind;
        let mut p = filled();
        let o = p.columns[0].obj;
        // A drawing three times as large as the frame: red right up to the frame's edges.
        for c in [SCALE_X, SCALE_Y] { p.object_mut(o).unwrap().channels[c].default = 300.0 }
        let b = p.graph.add_fx(o, Kind::Gaussian).unwrap();
        p.graph.node_mut(b).unwrap().params[0].default = 4.0;
        let f = render_frame(&p, 0, 1.0, false);
        assert_eq!(px(&f, 0, 20), [255, 0, 0, 255], "no fading at the edge: {:?}", px(&f, 0, 20));
        assert_eq!(px(&f, 39, 39), [255, 0, 0, 255]);
    }
    #[test]
    fn patterns_stay_on_the_scene_whatever_the_margin() {
        use crate::node_fx::Kind;
        for k in [Kind::Wave, Kind::Turbulence, Kind::Pixelate] {
            let mut p = filled();
            let o = p.columns[0].obj;
            for c in [SCALE_X, SCALE_Y] { p.object_mut(o).unwrap().channels[c].default = 300.0 }
            // Stripes, so the patterns have something to move.
            if let Some(r) = p.drawing_mut(0, 0).and_then(|d| d.edit_raster()) { for y in 0..40 { for x in (0..40).step_by(3) { r.px.edit()[(y * 40 + x) * 4..][..4].copy_from_slice(&[0, 0, 255, 255]) } } }
            let n = p.graph.add_fx(o, k).unwrap();
            if k == Kind::Pixelate { p.graph.node_mut(n).unwrap().params[0].default = 5.0 }
            let a = render_frame(&p, 0, 1.0, false);
            let b = render_region(&p, 0, 1.0, false, 10.0);
            for (x, y) in [(20, 20), (12, 27), (30, 8)] { assert_eq!(px(&a, x, y), px(&b, x + 10, y + 10), "{k:?} at {x},{y}") }
        }
    }
    #[test]
    fn virtual_frames_render_their_source() {
        let mut p = filled();
        p.columns[0].add_loop(0, 0);
        assert_eq!(px(&render_frame(&p, 2, 1.0, true), 20, 20), [255, 0, 0, 255]);
    }
}

#[cfg(test)]
mod lod_tests {
    use super::*;
    #[test]
    fn levels_follow_the_screen_size_and_averages_keep_coverage() {
        assert_eq!([4.0, 1.0, 0.8, 0.5, 0.3, 0.25, 0.1, 0.0001, f32::NAN].map(level_for), [0, 0, 0, 1, 1, 2, 3, 5, 0]);
        // Never coarser than the screen: at 70 % zoom, full size.
        assert_eq!(level_for(0.7), 0);
        assert_eq!(level_for(0.26), 1);
        // A one-pixel line, half covered once averaged by two: soft, not broken.
        let mut img = ColorImage::new([8, 4], egui::Color32::TRANSPARENT);
        for x in 0..8 { img.pixels[8 + x] = egui::Color32::from_rgba_premultiplied(0, 0, 0, 255) }
        let s = shrink(&img, 1);
        assert_eq!(s.size, [4, 2]);
        assert!(s.pixels[..4].iter().all(|p| p.a() == 128) && s.pixels[4..].iter().all(|p| p.a() == 0), "{:?}", s.pixels);
        // Odd sizes keep their last row and column.
        assert_eq!(shrink(&ColorImage::new([5, 3], egui::Color32::WHITE), 1).size, [3, 2]);
    }
}

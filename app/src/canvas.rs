//! Viewport: scene display, overlays and every drawing, vector and rigging tool gesture.
use crate::app::Studio;
use crate::brush_engine::{self, Blend, Brush, Stroke};
use crate::icon_data as ic;
use crate::icons;
use crate::model::*;
use crate::raster_tools::{self as rt, Cm, Float, Pixels, Target};
use crate::render::{FxCache, Skin, Textures, Tint};
use crate::{repeat, rig};
use crate::theme;
use crate::tools::{AnimMode, Opts, Region, Shape as Geo, SkelMode, Tool};
use crate::vector_tools::{self as vt, TapeMode, P};
use eframe::egui::{self, pos2, vec2, Color32, Event, Key, Mesh, PointerButton, Pos2, Rect, Sense, Shape, Stroke as Line, Ui, Vec2};
use std::sync::Arc;

type Pt = (f32, f32);
type Tag = (usize, P, Option<bool>);

/// `corner`: the corner of the selection it is scaled from, None for its anchor point.
#[derive(Clone, Copy)]
enum Grab { Move, Scale { pivot: Pt, corner: Option<usize> }, Rotate { pivot: Pt } }
/// What the selection turns, scales and flips about, and its angle since it was selected.
#[derive(Default)]
struct Pose {
    /// The layer, drawing and strokes it is about: another selection starts afresh.
    of: (usize, Option<u32>, Vec<usize>),
    /// None: the centre.
    anchor: Option<Pt>,
    /// Without an anchor, the centre it first turned about: the box around the strokes changes
    /// with the angle, and turning back must bring them back.
    hub: Option<Pt>,
    turn: f32,
}
/// A change made with the numbers of the Tool Properties.
pub enum Tune { Move(f32, f32), Scale(f32, f32), Turn(f32) }
/// What a gesture draws, kept to be drawn again by Ctrl + R. Points are in drawing space, from the
/// centre of the canvas, so that it can go on any drawing.
#[derive(Default, Clone)]
struct Trace {
    brush: Option<Brush>,
    /// Where the brush went, its pressure, the time since the point before, the lean of the pen.
    pts: Vec<(Pt, f32, f32, Option<[f32; 2]>)>,
    end: Pt,
    /// The same for the tools without a preset: from one width to the next.
    sweeps: Vec<(P, P)>,
}
enum Action {
    Raster(Stroke),
    Toonz { last: P, op: Cmop },
    /// A brush-engine stroke on a Toon Raster drawing.
    Inked(Box<CmStroke>),
    Vector(Vec<P>),
    EraseVector,
    Region { pts: Vec<Pt>, rect: bool },
    Shape(Pt, Pt),
    Animate { last: Pos2, obj: u32, before: Vec<crate::curve::Channel> },
    Gimbal(Xform),
    /// `sum`: all of the transform so far.
    Transform { grab: Grab, last: Pt, sum: Mat },
    /// The anchor point of the selection being placed.
    Anchor,
    Cp { stroke: usize, node: usize, part: u8 },
    Pinch { stroke: usize, orig: Vec<P>, s0: f32, start: Pt },
    Pump { stroke: usize, orig: Vec<P>, s0: f32, y: f32 },
    Magnet { last: Pt },
    /// Bucket held down and swept: each open area the pointer enters is filled once.
    FillDrag { last: Pt },
    Iron { stroke: usize },
    Hinge(Pt, Pt),
    Bend { a: Pt, b: Pt, orig: Vector, start: Pt },
    Tape(Tag),
    Joint(u32),
    Link(u32),
    Bone { id: u32, last: Pt, slide: bool },
    Ik { id: u32, grabbed: Pt },
    Hook(u32),
    Ruler(Pt),
    Peg(crate::pegs::Drag),
    Pan,
    Zoom,
    /// Ctrl + middle drag: zoom about the point where the drag began.
    ZoomAt(Pos2),
    /// Turning the view about the sheet.
    Rotate,
}
/// Handles of the Animate gimbal.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part { Free, X, Y, Rot, Scale, ScaleX, ScaleY }
/// A transform in progress, always applied from the values it started with.
pub struct Xform { part: Part, start: Pos2, last: Pos2, turn: f32, base: [f32; 5], pivot: Pos2, before: Vec<crate::curve::Channel>, obj: u32, global: bool, typed: crate::typed::Typed }
impl Xform {
    /// Back to where it started, to apply something else.
    fn restore(&mut self, st: &mut Studio) {
        if let Some(o) = st.project.object_mut(self.obj) { o.channels = self.before.clone() }
        self.global = st.opt.global_key && st.prefs.auto_key;
    }
}
/// Frames reached by the onion skin dots, on each side.
pub const ONION_REACH: i32 = 30;
#[derive(Clone, Copy)]
pub struct Cmop { erase: bool, paint: bool, target: Target, style: u32, only: Option<u32>, hard: f32, lock: bool, under: bool }
impl Cmop {
    fn apply(&self, p: u32, c: u32) -> u32 {
        if self.erase { return Cm::erase_px(p, c, self.target, self.only) }
        if !self.paint { return Cm::ink_px(p, c, self.style, self.lock, self.under) }
        let (i, q, t) = rt::unpack(p);
        if c < 128 { return p }
        let i = if self.target != Target::Areas && i != 0 { self.style } else { i };
        let q = if self.target != Target::Lines && self.only.is_none_or(|o| o == q) { self.style } else { q };
        rt::pack(i, q, t)
    }
}

/// The full brush engine on a Toon Raster drawing. The engine paints the stroke's coverage
/// (stamp, grain, taper, dynamics) into a scratch mask; every covered pixel then takes the
/// palette style with that coverage as its tone, so the stroke keeps its texture and soft edges
/// and still follows the palette when the style is recoloured.
pub struct CmStroke { stroke: Stroke, mask: Vec<u8>, base: Vec<u32>, op: Cmop,
}
impl CmStroke {
    fn new(brush: &Brush, c: &Cm, op: Cmop) -> Self {
        let mask = vec![0; c.px.len() * 4];
        CmStroke { stroke: Stroke::new(brush, [255, 255, 255, 255], c.w, c.h, &mask), mask, base: c.px.full().into_owned(), op }
    }
    /// The engine's brush for palette levels: coverage only, so no colour mixing or erasing of
    /// its own (the eraser subtracts coverage through the palette operation instead).
    fn brush(mut b: Brush) -> Brush {
        b.blend = Blend::Normal;
        b.lock_alpha = false;
        b.wet = 0.0;
        b
    }
    fn lay(&mut self, c: &mut Cm, r: brush_engine::Rect) -> brush_engine::Rect {
        let (w, h) = (c.w as i32, c.h as i32);
        let r = brush_engine::Rect { x0: r.x0.max(0), y0: r.y0.max(0), x1: r.x1.min(w), y1: r.y1.min(h) };
        if r.is_empty() || c.px.len() != self.base.len() { return r }
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let i = (y * w + x) as usize;
                let a = self.mask[i * 4 + 3] as u32;
                // Nothing laid (any more): the drawing as it was, so a preview taken back leaves no trace.
                c.px[i] = if a > 0 { self.op.apply(self.base[i], a) } else { self.base[i] };
            }
        }
        r
    }
    fn add(&mut self, c: &mut Cm, x: f32, y: f32, pressure: f32, dt: f32) -> brush_engine::Rect {
        let r = self.stroke.add(&mut self.mask, x, y, pressure, dt);
        self.lay(c, r)
    }
    fn finish(&mut self, c: &mut Cm, x: f32, y: f32) -> brush_engine::Rect {
        let r = self.stroke.finish(&mut self.mask, x, y);
        self.lay(c, r)
    }
}

pub struct View {
    pub pan: Vec2,
    pub zoom: f32,
    pub rot: f32,
    /// Several fingers are on a touch screen, and how they moved the canvas since the last frame.
    pub fingers: bool,
    pub nav: Option<crate::touch::Nav>,
    /// From the origin of the scene to the middle of the sheet, on screen.
    pub sheet: Vec2,
    pub flip: bool,
    pub camera_view: bool,
    /// What lies outside the camera frame is shown; off, only the frame's inside is.
    pub outside: bool,
    /// The viewer shows frames composited through the effects: playback waits for them.
    pub fx_live: bool,
    pub fx: bool,
    /// Light table: the other layers fade in the viewer only.
    pub light: bool,
    pub onion: bool,
    /// Frames shown, relative to the current one. Each can be switched on its own.
    pub marks: std::collections::BTreeSet<i32>,
    /// Exposed Frames Only: the marks step through drawings, frames holding one are skipped.
    /// Otherwise (Frames) each mark is one frame.
    pub onion_exposed: bool,
    /// Modal transform started with G, R or S.
    pub xform: Option<Xform>,
    /// Opacity of the whole onion skin.
    pub onion_opacity: f32,
    /// Opacity chosen for a mark, from 0 to 1, on top of the one of the whole onion skin. The
    /// others fade with their distance.
    pub onion_levels: std::collections::BTreeMap<i32, f32>,
    pub onion_fixed: Vec<usize>,
    /// Drawings of the onion skin taken off their pegs.
    pub pegs: crate::pegs::Pegs,
    pub grid: bool,
    pub safe: bool,
    pub selected: Vec<usize>,
    pub float: Option<(usize, u32, Float)>,
    float_tex: Option<egui::TextureHandle>,
    pose: Pose,
    /// The change under way in the Tool Properties, for Ctrl + R.
    tuning: Option<(Grab, Mat)>,
    pub cp: Option<(usize, Option<usize>)>,
    pub text: Option<crate::text_tool::Typing>,
    pub ruler: Option<(Pt, Pt)>,
    hinge: Option<(Pt, Pt)>,
    poly: Vec<Pt>,
    clip_v: Vec<VStroke>,
    clip_f: Option<Float>,
    pub hover: bool,
    pub fit: bool,
    /// Follow the window size until the user pans or zooms.
    auto_fit: bool,
    /// On its way to the whole sheet: how far, from where, and the last place shown.
    way: Option<(f32, Place, Place)>,
    last_size: Vec2,
    pub tex: Textures,
    /// Screen pixels per drawing pixel of the active layer, as last shown.
    pub px: f32,
    /// Last place the pointer was seen over the canvas: a pen leaving the tablet takes the
    /// pointer away, and a stroke must end where the pen was, not anywhere else.
    pub last_pos: Option<Pos2>,
    /// Last pen pressure, and when it came: a frame that brings only pointer moves while the pen
    /// is down keeps it, rather than jumping to full pressure or to a speed estimate.
    pub pen: Option<(f64, f32)>,
    /// Wintab pressures of this frame, oldest first (filled by the app each frame).
    pub wintab: Vec<f32>,
    /// Pointer moves that came with them but wait for the next frame, after the stroke's end.
    pub later_moves: usize,
    /// The pen has told a pressure during this stroke, and where it has been since it lost it.
    pressed: bool,
    lifting: Vec<Pos2>,
    /// Where the stroke was last drawn to: it ends there, not where the pointer went since.
    drawn: Option<Pos2>,
    /// How the pen last leant on the screen, from either source; None for a pen that does not tell.
    pub tilt: Option<crate::tablet::Lean>,
    /// A Wintab tablet answered.
    pub wintab_found: bool,
    /// Where the last pen pressure came from, for Tool Properties.
    pub pen_src: &'static str,
    /// Right-click menu of the canvas, where it opened.
    pub menu: Option<Pos2>,
    pub fxc: FxCache,
    /// The compositor's preview, at its own size.
    pub fxp: FxCache,
    act: Option<Action>,
    trace: Trace,
    /// The pen as the Smooth of the tool in hand steadies it.
    steady: Steady,
}
impl Default for View {
    fn default() -> Self {
        Self {
            pan: Vec2::ZERO, zoom: 0.4, rot: 0.0, fingers: false, nav: None, sheet: Vec2::ZERO, flip: false, camera_view: true, outside: true, fx_live: false, fx: true, light: false, onion: true, marks: [-3, -2, -1, 1, 2].into(), onion_exposed: false, xform: None,
            onion_opacity: 0.35, onion_levels: Default::default(), onion_fixed: vec![], pegs: Default::default(), grid: false, safe: false, selected: vec![], float: None,
            float_tex: None, pose: Pose::default(), tuning: None, cp: None, text: None, ruler: None, hinge: None, poly: vec![], clip_v: vec![], clip_f: None,
            hover: false, fit: true, auto_fit: true, way: None, last_size: Vec2::ZERO, tex: Textures::default(), px: 1.0, last_pos: None, pen: None, tilt: None, wintab: vec![], later_moves: 0, pressed: false, lifting: vec![], drawn: None, wintab_found: false, pen_src: "", menu: None, fxc: FxCache::default(), fxp: FxCache::default(), act: None, trace: Trace::default(), steady: Steady::default(),
        }
    }
}
/// Pan, zoom and angle of the view.
type Place = (Vec2, f32, f32);
/// Seconds the view takes to show the whole sheet again.
const BACK: f32 = 0.24;
impl View {
    fn place(&self) -> Place { (self.pan, self.zoom, self.rot) }
    /// The whole sheet again, upright, the view gliding there.
    pub fn whole(&mut self) { self.way = Some((0.0, self.place(), self.place())); self.auto_fit = false }
    /// One step of that way. Anything else that moves the view, or begins on it, ends it there.
    fn glide(&mut self, dt: f32, zoom: f32) {
        let Some((t, from, last)) = self.way.take() else { return };
        if self.fit || self.act.is_some() || last != self.place() { return }
        let t = t + dt.min(0.05) / BACK;
        if t >= 1.0 { (self.fit, self.rot) = (true, 0.0); return }
        let k = t * t * (3.0 - 2.0 * t);
        (self.pan, self.zoom, self.rot) = (from.0 * (1.0 - k), from.1 * (zoom / from.1).powf(k), from.2 * (1.0 - k));
        self.way = Some((t, from, self.place()));
    }
    /// The light table is for work: seeing the effects puts it aside until they are hidden again.
    pub fn light_shown(&self) -> bool { self.light && !self.fx }
    /// Turned on while the effects are seen, it hides them.
    pub fn toggle_light(&mut self) { if self.light_shown() { self.light = false } else { (self.light, self.fx) = (true, false) } }
    /// Keep the current zoom whatever the window does.
    #[cfg(test)]
    pub fn freeze(&mut self) { (self.fit, self.auto_fit, self.zoom) = (false, false, 1.0) }
    pub fn onion_range(&mut self, sign: i32, n: i32) {
        self.marks.retain(|m| m.signum() != sign);
        self.marks.extend((1..=n).map(|k| k * sign));
    }
    /// Opacity of the mark `k`, the `rank`th shown on its side.
    pub fn onion_level(&self, k: i32, rank: i32) -> f32 { self.onion_levels.get(&k).copied().unwrap_or(1.0 / (rank.max(1) as f32).sqrt()) }
    /// Something is being drawn, transformed or typed.
    pub fn gesture(&self) -> bool { self.act.is_some() || self.xform.is_some() || self.text.is_some() }
    /// Ends the action of the pointer, whatever it was: true when there was one.
    pub fn let_go_act(&mut self) -> bool { self.lifting.clear(); self.act.take().is_some() }
    pub fn busy(&self) -> bool { self.act.is_some() || self.xform.is_some() || self.float.is_some() || self.text.is_some() }
}

fn pp(m: Mat, p: Pt) -> Pos2 { let (x, y) = m.apply(p.0, p.1); pos2(x, y) }
/// The texture of a drawing at the detail it is shown with, and the drawing's size (the quad
/// keeps it whatever the texture's resolution).
/// A blend mode tried on a layer or on a node.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BlendTry { Layer(u32, usize), Node(u32, usize) }
/// The scene with a blend mode tried.
pub fn with_blend(p: &Project, t: BlendTry) -> Project {
    let mut q = p.clone();
    match t {
        BlendTry::Layer(obj, i) => q.graph.set_blend(obj, i),
        BlendTry::Node(id, i) => q.graph.set_mode(id, i),
    }
    q
}
/// Show `t` in the viewer and the compositor's preview for as long as it is pointed at.
pub fn try_blend(ui: &Ui, t: BlendTry) {
    let ctx = ui.ctx();
    let id = egui::Id::new("blend-try");
    let was: Option<(BlendTry, u64)> = ctx.data(|d| d.get_temp(id));
    if was.map(|w| w.0) != Some(t) { ctx.request_repaint() }
    let now = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(id, (t, now)));
}
/// The blend mode pointed at in a list now (this pass or the two before: the list may be drawn
/// after what shows it, and a frame may take two passes).
pub fn blend_tried(ctx: &egui::Context) -> Option<BlendTry> {
    let was: Option<(BlendTry, u64)> = ctx.data(|d| d.get_temp(egui::Id::new("blend-try")));
    let now = ctx.cumulative_pass_nr();
    was.filter(|w| w.1 + 2 >= now).map(|w| w.0)
}
/// The blend modes as a list, by family; the one clicked. The one pointed at is told by
/// `hovered_blend` right after.
pub fn blend_list(ui: &mut Ui, cur: Option<usize>) -> Option<usize> {
    let mut picked = None;
    let mut over = None;
    for (g, modes) in crate::node_fx::BLEND_GROUPS.iter().enumerate() {
        if g > 0 { ui.separator(); }
        for &i in modes.iter() {
            let r = ui.selectable_label(cur == Some(i), crate::node_fx::blend_name(i));
            if r.hovered() { over = Some(i) }
            if r.clicked() { picked = Some(i) }
        }
    }
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("blend-over"), over));
    picked
}
pub fn hovered_blend(ui: &Ui) -> Option<usize> { ui.ctx().data_mut(|d| d.remove_temp::<Option<usize>>(egui::Id::new("blend-over"))).flatten() }
fn drawing_tex(ui: &Ui, v: &mut View, d: &Drawing, pr: &Project, at: (usize, usize), tint: Tint, m: Mat) -> (crate::gpu_view::Tex, f32, f32) {
    let (w, h) = match d { Drawing::Raster(r) => (r.w, r.h), Drawing::Toonz(c) => (c.w, c.h), Drawing::Vector(_) => (pr.width, pr.height) };
    (v.tex.get_at(ui.ctx(), d, pr, &pr.column_colors(at.0, at.1), tint, m.factor() * ui.ctx().pixels_per_point()), w as f32, h as f32)
}
fn quad(p: &egui::Painter, tex: egui::TextureId, m: Mat, w: f32, h: f32, opacity: f32) {
    let mut mesh = Mesh::with_texture(tex);
    // tint is premultiplied, so equal channels scale colour and alpha together
    let c = Color32::from_white_alpha((opacity.clamp(0.0, 1.0) * 255.0) as u8);
    for (x, y) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
        mesh.vertices.push(egui::epaint::Vertex { pos: pp(m, ((x - 0.5) * w, (y - 0.5) * h)), uv: pos2(x, y), color: c });
    }
    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
    p.add(Shape::mesh(mesh));
}
/// Cover everything outside the frame `w` × `h` placed by `m`: a ring between it and a frame
/// far larger, both turned with the view.
fn hide_outside(p: &egui::Painter, m: Mat, w: f32, h: f32) {
    let inner = corners(m, w, h);
    let outer = corners(m, w * 400.0, h * 400.0);
    let mut mesh = Mesh::default();
    for v in inner[..4].iter().chain(&outer[..4]) { mesh.colored_vertex(*v, theme::canvas()) }
    for i in 0..4u32 {
        let j = (i + 1) % 4;
        mesh.add_triangle(i, j, 4 + j);
        mesh.add_triangle(i, 4 + j, 4 + i);
    }
    p.add(Shape::mesh(mesh));
}
fn corners(m: Mat, w: f32, h: f32) -> Vec<Pos2> {
    [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5), (-0.5, -0.5)].iter().map(|(x, y)| pp(m, (x * w, y * h))).collect()
}

/// Where nothing is drawn on a transparent background: squares of the same size at any zoom, that
/// move and turn with the sheet. `c`: its corners.
pub fn chequer(p: &egui::Painter, c: &[Pos2]) {
    const S: f32 = 16.0;
    let id = egui::Id::new("chequer");
    let tex: egui::TextureHandle = p.ctx().data(|d| d.get_temp(id)).unwrap_or_else(|| {
        let (a, b) = (Color32::from_gray(0x9c), Color32::from_gray(0xc4));
        let t = p.ctx().load_texture("chequer", egui::ColorImage { size: [2, 2], pixels: vec![b, a, a, b] }, egui::TextureOptions { wrap_mode: egui::TextureWrapMode::Repeat, ..egui::TextureOptions::NEAREST });
        p.ctx().data_mut(|d| d.insert_temp(id, t.clone()));
        t
    });
    let (w, h) = (c[0].distance(c[1]) / S, c[0].distance(c[3]) / S);
    let mut m = egui::Mesh::with_texture(tex.id());
    for (at, uv) in c.iter().zip([(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)]) { m.vertices.push(egui::epaint::Vertex { pos: *at, uv: pos2(uv.0, uv.1), color: Color32::WHITE }) }
    m.indices = vec![0, 1, 2, 0, 2, 3];
    p.add(m);
}

/// View switches, shown in the pill at the top right.
pub fn header(ui: &mut Ui, st: &mut Studio) {
    let v = &mut st.view;
    let on = v.onion;
    icons::toggle(ui, &mut v.outside, &ic::VIEW_CAMERA, "Show what is outside the camera frame");
    icons::toggle(ui, &mut v.fx, &ic::SHADERFX, "Show effects and blend modes");
    icons::toggle(ui, &mut v.onion, if on { &ic::ONIONSKIN_ON } else { &ic::ONIONSKIN_OFF }, "Show onion skin (chosen layer by layer in the timeline)");
    icons::toggle(ui, &mut v.grid, &ic::GRID, "Grid");
    icons::toggle(ui, &mut v.safe, &ic::OVERLAY, "Safe areas");
    icons::toggle(ui, &mut v.flip, &ic::MOD_MIRROR, "Flip view");
    if icons::btn(ui, &ic::ZOOM_ALL, "Fit view").clicked() { v.whole() }
    ui.add_sized([46.0, 28.0], egui::Label::new(egui::RichText::new(format!("{:.0}%", v.zoom * 100.0)).color(theme::dim())));
}

pub fn ui(ui: &mut Ui, st: &mut Studio) {
    st.settle_tool();
    let (full, resp) = ui.allocate_exact_size(ui.available_size().max(vec2(10.0, 10.0)), Sense::drag());
    // The picture is centred in what the floating panels leave free, but the canvas runs under them.
    let i = st.insets;
    let rect = Rect::from_min_max(full.min + vec2(i[0], i[1]), full.max - vec2(i[2], i[3]));
    let p = ui.painter_at(full);
    p.rect_filled(full, 0.0, theme::canvas());
    // Fixed to the window: the dots never follow panning or zooming.
    crate::widgets::dots(&p, full, vec2(14.0, 14.0), 28.0);
    if st.view.auto_fit && st.view.last_size != rect.size() { st.view.fit = true }
    st.view.last_size = rect.size();
    let whole = (rect.width() / st.project.width as f32).min(rect.height() / st.project.height as f32) * 0.92;
    st.view.glide(ui.input(|i| i.stable_dt), whole);
    if st.view.way.is_some() { ui.ctx().request_repaint() }
    if st.view.fit {
        (st.view.fit, st.view.auto_fit) = (false, true);
        st.view.pan = Vec2::ZERO;
        st.view.zoom = whole;
    }
    let f = st.frame as f32;
    let (w, h) = (st.project.width as f32, st.project.height as f32);
    let cam = st.project.world(st.project.camera, f);
    let c = rect.center() + st.view.pan;
    let z = st.view.zoom;
    let mut screen = Mat::translate(c.x, c.y).mul(Mat::rotate(st.view.rot)).mul(Mat([if st.view.flip { -z } else { z }, 0.0, 0.0, z, 0.0, 0.0]));
    if st.view.camera_view { screen = screen.mul(cam.inverse()) }
    // The sheet is what the camera frames.
    st.view.sheet = pp(screen.mul(cam), (0.0, 0.0)) - c;
    st.view.hover = resp.contains_pointer();
    housekeeping(st);
    crate::pegs::update(st);
    input(ui, st, &resp, rect, screen);

    // ---- scene
    st.view.tex.begin(&st.project);
    let cam_screen = screen.mul(cam);
    let b = st.project.background;
    let bg = corners(cam_screen, w, h);
    if b[3] < 255 { chequer(&p, &bg) }
    p.add(Shape::convex_polygon(bg[..4].to_vec(), Color32::from_rgba_unmultiplied(b[0], b[1], b[2], b[3]), Line::NONE));
    // A blend mode pointed at in a list shows as if picked, composited.
    let tried = blend_tried(ui.ctx()).map(|t| with_blend(&st.project, t));
    // With effects hidden, only masks show: blend modes are as Normal, unless the preferences
    // say otherwise.
    let hidden = !st.view.fx && tried.is_none();
    let (mix_on, flat) = (st.prefs.quick_mix, hidden && !st.prefs.quick_blends);
    let plain = if tried.is_some() { None } else { let p = &st.project; p.graph.stack_as(&|g| p.opacity(g, f) >= 1.0, flat) };
    let drawing = matches!(st.view.act, Some(Action::Raster(_) | Action::Toonz { .. } | Action::Inked(_) | Action::Magnet { .. } | Action::Pinch { .. } | Action::Pump { .. }));
    let (frame, col, playing) = (st.frame, st.col, st.playing);
    // Pegs and cameras do not change which layer is being worked on.
    let active = if st.project.group(st.obj).is_some() { st.obj } else { st.project.columns.get(col).map_or(0, |c| c.obj) };
    let Studio { project, view, .. } = &mut *st;
    view.fx_live = false;
    let skins: Vec<usize> = if view.onion && !playing { (0..project.columns.len()).filter(|c| project.skinned(*c)).collect() } else { vec![] };
    // Mixed or composited, layers make one picture: their onion skins are laid in it, each right
    // under its layer. Those of layers that join it nowhere stay under everything.
    let linear = project.profile == Profile::Linear;
    let light = view.light_shown() && !playing;
    // The light table: a white veil over the paper and every layer but the ones worked on.
    let veil = |p: &egui::Painter| { p.add(Shape::convex_polygon(bg[..4].to_vec(), VEIL, Line::NONE)); };
    // Layers, opacity, masks and blend modes mixed on the graphics card as the viewer draws:
    // at once, with effect preview when the graph needs nothing more, and without it always
    // (heavier effects then left out).
    let simple = plain.is_some() && !linear && tried.is_none();
    let joined: Vec<u32> = if simple || skins.is_empty() { vec![] } else { tried.as_ref().unwrap_or(project).graph.joins().iter().map(|j| j.2).collect() };
    let (inside, below): (Vec<usize>, Vec<usize>) = skins.iter().filter(|c| !light || !project.lit(**c, active)).partition(|c| joined.contains(&project.columns[**c].obj));
    let laid: Vec<Skin> = inside.iter().flat_map(|c| laid_skins(project, view, *c, frame)).collect();
    let quick = if simple || !mix_on { None } else { mixed(ui, project, tried.as_ref(), view, frame, screen, full, (hidden, flat), &laid) };
    if let Some(shown) = quick {
        for c in &below { onion(ui, &p, project, view, *c, frame, screen) }
        if let Some(id) = shown {
            p.image(id, full, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        if light { veil(&p); lit(ui, &p, project, view, &skins, active, frame, screen) }
    } else if simple || !view.fx && tried.is_none() {
        let order = plain.unwrap_or_else(|| project.columns.iter().map(|c| c.obj).collect());
        let cols: Vec<usize> = order.iter().filter_map(|o| project.column_of(*o).filter(|i| project.shown(*i))).collect();
        // Each onion skin sits right under its layer; those of hidden layers under everything.
        for c in skins.iter().filter(|c| !cols.contains(c)) { onion(ui, &p, project, view, *c, frame, screen) }
        for pass in if light { &[false, true][..] } else { &[true][..] } {
            for &i in cols.iter().filter(|i| !light || project.lit(**i, active) == *pass) {
                if skins.contains(&i) { onion(ui, &p, project, view, i, frame, screen) }
                layer(ui, &p, project, view, i, frame, screen, 1.0);
            }
            if !pass { veil(&p) }
        }
    } else {
        for c in &below { onion(ui, &p, project, view, *c, frame, screen) }
        // Node graph: CPU composite, at a resolution matched to what is visible.
        let px = view.zoom * ui.ctx().pixels_per_point();
        let mut scale = if px > 0.5 { 1.0 } else if px > 0.25 { 0.5 } else { 0.25 };
        if playing { scale = f32::min(scale, 0.5) }
        if drawing { scale = 0.25 }
        // With the paper included, linear blending is exact; onion skins under everything need it left out.
        let paper = linear && !light && below.is_empty();
        // Effects apply to the whole level, not only inside the camera frame: with what is
        // outside the frame shown, the composite reaches as far as the view does (in steps of an
        // eighth of the frame, so panning does not render it again at every pixel).
        let pad = if view.outside && !drawing {
            let inv = cam_screen.inverse();
            let need = [full.min, full.max, pos2(full.min.x, full.max.y), pos2(full.max.x, full.min.y)].iter()
                .map(|q| { let (x, y) = inv.apply(q.x, q.y); (x.abs() - w / 2.0).max(y.abs() - h / 2.0) })
                .fold(0.0_f32, f32::max);
            let step = w.max(h) / 8.0;
            ((need / step).ceil() * step).clamp(0.0, w.max(h) * 0.75)
        } else { 0.0 };
        // Played, the whole play range must fit in memory, or frames would be rendered again at
        // every pass: the resolution is lowered just enough for that, while it plays only.
        let range = project.play_range();
        if playing { scale = scale.min(FxCache::fit(project, pad, FxCache::distinct(project, range))) }
        view.fxc.set_skins(laid);
        view.fxc.set_play(playing.then_some(range));
        let shown = view.fxc.get(ui.ctx(), tried.as_ref().unwrap_or(project), frame, scale, paper, drawing, pad);
        view.fx_live = !drawing;
        if playing && !drawing { view.fxc.load_ahead(project, frame, project.play_range()) }
        if let Some((t, pad)) = shown { quad(&p, t.id(), cam_screen, w + 2.0 * pad, h + 2.0 * pad, 1.0) }
        if light { veil(&p); lit(ui, &p, project, view, &skins, active, frame, screen) }
        // The preview lags behind the pen in resolution: show the live layer on top of it.
        if let (true, Some(d)) = (drawing && !light, project.drawing(col, frame)) {
            let m = screen.mul(project.world(project.columns[col].obj, f));
            let (t, w, h) = drawing_tex(ui, view, d, project, (col, frame), Tint::None, m);
            quad(&p, t.id(), m, w, h, 0.6);
        }
    }
    // Outside the camera frame hidden: the canvas colour all round it.
    if !st.view.outside { hide_outside(&p, cam_screen, w, h) }
    // ---- overlays
    if st.view.grid {
        let c = Line::new(1.0_f32, Color32::from_rgba_unmultiplied(120, 120, 140, 50));
        let mut x = 0.0;
        while x <= w / 2.0 { for s in [-x, x] { p.line_segment([pp(cam_screen, (s, -h / 2.0)), pp(cam_screen, (s, h / 2.0))], c); } x += 60.0 }
        let mut y = 0.0;
        while y <= h / 2.0 { for s in [-y, y] { p.line_segment([pp(cam_screen, (-w / 2.0, s)), pp(cam_screen, (w / 2.0, s))], c); } y += 60.0 }
    }
    if st.view.safe { for k in [0.9, 0.8] { p.add(Shape::line(corners(cam_screen, w * k, h * k), Line::new(1.0_f32, Color32::from_rgb(120, 170, 220)))); } }
    for s in bg.windows(2) { p.add(Shape::dashed_line(s, Line::new(1.0_f32, Color32::from_rgb(210, 60, 60)), 4.0, 4.0)); }
    overlay(ui, st, &p, screen, &resp);
    if turning(ui, st) || st.tool == Tool::Rotate { rose(&p, rect, rect.center() + st.view.pan + st.view.sheet, st.view.rot) }
    // Right click: a menu, when no gesture uses that button.
    if resp.hovered() && ui.input(|i| i.pointer.secondary_clicked()) && st.view.act.is_none() && st.view.poly.is_empty() && !st.modal() {
        st.view.menu = ui.input(|i| i.pointer.interact_pos());
    }
    crate::pegs::note(ui, st, rect);
    canvas_menu(ui, st);
}
fn canvas_menu(ui: &Ui, st: &mut Studio) {
    let Some(at) = st.view.menu else { return };
    let mut close = false;
    let area = egui::Area::new(egui::Id::new("canvas menu")).order(egui::Order::Foreground).fixed_pos(at).constrain(true).show(ui.ctx(), |ui| {
        egui::Frame::menu(ui.style()).show(ui, |ui| {
            ui.set_min_width(220.0);
            let item = |ui: &mut Ui, i: &icons::Icon, t: &str, k: &str| ui.add(icons::button(ui, i, t).shortcut_text(crate::shortcuts::shown(k)).frame(false).min_size(vec2(220.0, 24.0))).clicked();
            let mut go = |hit: bool, f: &mut dyn FnMut(&mut Studio), st: &mut Studio| if hit { f(st); close = true };
            go(item(ui, &ic::LOOP_BACK, "Undo", "Ctrl Z"), &mut |st| st.undo(), st);
            go(item(ui, &ic::LOOP_FORWARDS, "Redo", "Ctrl Shift Z"), &mut |st| st.redo(), st);
            if let Some(n) = repeat::name(st).map(|n| format!("Repeat: {n}")) { go(item(ui, &ic::FILE_REFRESH, &n, "Ctrl R"), &mut |st| repeat::again(st), st) }
            ui.separator();
            if matches!(st.tool, Tool::Animate | Tool::Skeleton) {
                go(item(ui, &ic::KEY_HLT, "Insert keyframe", ""), &mut key_moved, st);
                ui.separator();
            }
            if has_selection(st) {
                go(item(ui, &ic::X, "Cut", "Ctrl X"), &mut |st| cut(st), st);
                go(item(ui, &ic::COPYDOWN, "Copy", "Ctrl C"), &mut |st| copy(st), st);
                go(item(ui, &ic::FLIP_HORIZONTAL, "Flip horizontally", ""), &mut |st| flip_op(st, false), st);
                go(item(ui, &ic::FLIP_VERTICAL, "Flip vertically", ""), &mut |st| flip_op(st, true), st);
                go(item(ui, &ic::TRASH, "Delete", "Del"), &mut |st| repeat::run(st, "Delete the selection", delete), st);
            }
            if !st.view.clip_v.is_empty() || st.view.clip_f.is_some() { let ctx = ui.ctx().clone(); go(item(ui, &ic::PASTEDOWN, "Paste", "Ctrl V"), &mut |st| paste_op(&ctx, st), st); }
            if st.active_kind() == Some(LevelKind::Vector) {
                go(item(ui, &ic::SELECT_EXTEND, "Select all strokes", ""), &mut |st| { st.set_tool(Tool::Select); st.view.selected = peek(st).map_or(vec![], |v| (0..v.strokes.len()).collect()) }, st);
            }
            go(item(ui, &ic::FILE_NEW, "New drawing", "Shift N"), &mut |st| repeat::run(st, "New drawing", crate::timeline::new_drawing), st);
            go(item(ui, &ic::DUPLICATE, "Duplicate drawing", "D"), &mut |st| repeat::run(st, "Duplicate drawing", crate::timeline::duplicate), st);
            ui.separator();
            go(item(ui, &ic::ZOOM_ALL, "Fit view", "0"), &mut |st| st.view.whole(), st);
            go(item(ui, &ic::MOD_MIRROR, if st.view.flip { "Unflip view" } else { "Flip view" }, "Shift H"), &mut |st| st.view.flip = !st.view.flip, st);
            go(item(ui, &ic::ONIONSKIN_ON, if st.view.onion { "Hide onion skin" } else { "Show onion skin" }, "Shift O"), &mut |st| st.view.onion = !st.view.onion, st);
            if !st.view.pegs.shifts.is_empty() { go(item(ui, &ic::TOOL_OUT_OF_PEG, "Back on pegs", "Alt Shift P"), &mut |st| st.view.pegs.back(), st) }
            go(item(ui, &ic::LIGHT, if st.view.light_shown() { "Light table off" } else { "Light table on" }, ""), &mut |st| st.view.toggle_light(), st);
            go(item(ui, &ic::GRID, if st.view.grid { "Hide grid" } else { "Show grid" }, "Shift G"), &mut |st| st.view.grid = !st.view.grid, st);
            if st.project.columns.get(st.col).is_some_and(|c| c.clip.is_none()) {
                ui.separator();
                go(item(ui, &ic::IMAGE_DATA, "Layer aspect ratio…", ""), &mut |st| { let c = st.col; crate::dialogs::ask_layer_size(st, c) }, st);
            }
        });
    });
    let outside = ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p)) && !i.pointer.secondary_pressed());
    if close || outside || ui.input(|i| i.key_pressed(Key::Escape)) { st.view.menu = None }
}
/// Size of the stamp the brush or the eraser paints now, in drawing pixels.
/// Whether the tool paints with the brush presets here.
pub fn uses_presets(st: &Studio) -> bool {
    match st.active_kind() {
        Some(LevelKind::Raster) => true,
        Some(LevelKind::Toonz) => matches!(st.tool, Tool::Brush | Tool::Eraser | Tool::Geometric),
        _ => false,
    }
}
/// The size of the tool in hand: Tool Properties, Hold B / Hold E and [ ] all read and write this.
pub fn tool_size(st: &Studio) -> f32 {
    if uses_presets(st) { st.active_brush().size } else { st.opt.size }
}
pub fn set_tool_size(st: &mut Studio, v: f32) {
    if !v.is_finite() { return }
    if uses_presets(st) && st.tool == Tool::Eraser { st.eraser.size = v.clamp(1.0, 600.0) }
    else if uses_presets(st) {
        let i = st.brush_index();
        let b = &mut st.brushes[i];
        // Within the brush's own limits.
        b.size = v.clamp(b.min_size.max(1.0), b.max_size.clamp(1.0, 600.0).max(b.min_size.max(1.0)));
    } else { st.opt.size = v.clamp(0.5, 300.0) }
}

/// The veil of the light table: the other layers keep a third of their contrast. Premultiplied by
/// hand: `from_rgba_unmultiplied` goes through linear light, and light colours came out plain white.
const VEIL: Color32 = Color32::from_rgba_premultiplied(168, 168, 168, 168);
/// One layer, straight from its drawing or its video.
/// The scene mixed on the graphics card at the size of the viewer: `Some(None)` when it shows
/// nothing, None when it cannot be (no wgpu, or a graph that needs effect preview).
#[allow(clippy::too_many_arguments)]
fn mixed(ui: &Ui, pr: &Project, tried: Option<&Project>, v: &mut View, frame: usize, screen: Mat, full: Rect, how: (bool, bool), skins: &[Skin]) -> Option<Option<egui::TextureId>> {
    use crate::node_fx::Quick;
    if !crate::gpu_view::ready() { return None }
    let Some(q) = crate::render::quick(tried.unwrap_or(pr), frame, how.0, how.1, skins)? else { return Some(None) };
    fn objs(q: &Quick, out: &mut Vec<u32>) {
        let mut go = |q: &Option<Box<Quick>>| if let Some(q) = q { objs(q, out) };
        match q {
            Quick::Layer(o) => out.push(*o),
            Quick::Blend { bg, fg, mask, .. } => { go(bg); go(mask); objs(fg, out) }
            Quick::Alpha(a, m) => { objs(a, out); objs(m, out) }
            Quick::Invert(m) | Quick::Fade(m, _) => objs(m, out),
            Quick::Mix(a, b, m) => { go(a); go(b); objs(m, out) }
        }
    }
    let mut list = vec![];
    objs(&q, &mut list);
    let ppp = ui.ctx().pixels_per_point();
    let (w, h) = ((full.width() * ppp).round() as u32, (full.height() * ppp).round() as u32);
    let f = frame as f32;
    let mut leaves = std::collections::HashMap::new();
    let placed = |m: Mat, tw: f32, th: f32| [(-tw / 2.0, -th / 2.0), (tw / 2.0, -th / 2.0), (tw / 2.0, th / 2.0), (-tw / 2.0, th / 2.0)]
        .map(|c| { let s = pp(m, c); [(s.x - full.min.x) * ppp, (s.y - full.min.y) * ppp] });
    for obj in list {
        // As the render draws a layer: visible or not, with its own opacity (groups fade in the graph).
        let Some(i) = pr.column_of(obj).filter(|i| pr.columns[*i].visible) else { continue };
        let m = screen.mul(pr.world(obj, f));
        let (tex, tw, th) = if let Some(c) = &pr.columns[i].clip {
            let Some(r) = c.peek(ui.ctx(), pr, frame) else { continue };
            let (w, h) = c.fit(pr.width, pr.height);
            (v.tex.video(ui.ctx(), obj, &r), w, h)
        } else if let Some(d) = pr.drawing(i, frame) {
            drawing_tex(ui, v, d, pr, (i, frame), Tint::None, m)
        } else { continue };
        leaves.insert(obj, crate::gpu_view::Leaf { tex, corners: placed(m, tw, th), opacity: pr.opacity(obj, f), light: pr.opacity(obj, f) });
    }
    for (i, s) in skins.iter().enumerate() {
        let Some(d) = pr.drawing(s.col, s.frame) else { continue };
        let m = screen.mul(s.m);
        let (tex, tw, th) = drawing_tex(ui, v, d, pr, (s.col, s.frame), if s.before { Tint::Before } else { Tint::After }, m);
        leaves.insert(crate::node_fx::skin_leaf(i), crate::gpu_view::Leaf { tex, corners: placed(m, tw, th), opacity: s.opacity, light: crate::render::skin_light(s.opacity) });
    }
    crate::gpu_view::mix(&q, &leaves, w, h, pr.profile == Profile::Linear)
}
/// The layers worked on over the veil of the light table, each on its onion skin.
#[allow(clippy::too_many_arguments)]
fn lit(ui: &Ui, p: &egui::Painter, pr: &Project, v: &mut View, skins: &[usize], active: u32, frame: usize, screen: Mat) {
    for i in (0..pr.columns.len()).filter(|i| pr.lit(*i, active) && pr.shown(*i)) {
        if skins.contains(&i) { onion(ui, p, pr, v, i, frame, screen) }
        layer(ui, p, pr, v, i, frame, screen, 1.0);
    }
}
fn layer(ui: &Ui, p: &egui::Painter, pr: &Project, v: &mut View, i: usize, frame: usize, screen: Mat, dim: f32) {
    let (f, obj) = (frame as f32, pr.columns[i].obj);
    let (m, o) = (screen.mul(pr.world(obj, f)), pr.opacity(obj, f) * pr.group_opacity(obj, f) * dim);
    if let Some(c) = &pr.columns[i].clip {
        let Some(r) = c.peek(ui.ctx(), pr, frame) else { return };
        let (w, h) = c.fit(pr.width, pr.height);
        quad(p, v.tex.video(ui.ctx(), obj, &r).id(), m, w, h, o);
    } else if let Some(d) = pr.drawing(i, frame) {
        let (t, w, h) = drawing_tex(ui, v, d, pr, (i, frame), Tint::None, m);
        quad(p, t.id(), m, w, h, o);
    }
}

/// Every frame an onion dot stands for, with its offset: literal frames, or the drawings and
/// keyframes of one layer counted from the playhead.
/// The frames the onion skin marks stand for: (offset, frame). Frames: every frame around the
/// playhead. Exposed Frames Only: the frames where the drawings before and after are exposed,
/// one per drawing, the current one and holds left out.
pub fn onion_targets(pr: &Project, col: usize, frame: usize, exposed: bool) -> Vec<(i32, usize)> {
    let mut out = vec![];
    if !exposed {
        for k in (-ONION_REACH..=ONION_REACH).filter(|k| *k != 0) { if frame as i32 + k >= 0 { out.push((k, (frame as i32 + k) as usize)) } }
        return out;
    }
    let Some(c) = pr.columns.get(col) else { return out };
    let here = c.cell(frame);
    let hit = |f: usize| c.cell(f).is_some() && (f == 0 || c.cell(f) != c.cell(f - 1)) && c.cell(f) != here;
    let end = pr.len();
    out.extend((0..frame).rev().filter(|f| hit(*f)).take(ONION_REACH as usize).enumerate().map(|(i, f)| (-(i as i32) - 1, f)));
    out.extend((frame + 1..end).filter(|f| hit(*f)).take(ONION_REACH as usize).enumerate().map(|(i, f)| (i as i32 + 1, f)));
    out
}
/// The onion skin of a layer for the composite, the furthest drawings first.
fn laid_skins(pr: &Project, v: &View, col: usize, frame: usize) -> Vec<Skin> {
    crate::pegs::ghosts(pr, v, col, frame).into_iter().rev().map(|g| Skin {
        col, obj: g.obj, frame: g.frame, m: v.pegs.of(&g).mul(pr.world(g.obj, g.frame as f32)), opacity: g.opacity, before: g.side == 0, tint: v.tex.tints[g.side],
    }).collect()
}
fn onion(ui: &Ui, p: &egui::Painter, pr: &Project, v: &mut View, col: usize, frame: usize, screen: Mat) {
    // The nearest frames are painted last, on top of the others.
    for g in crate::pegs::ghosts(pr, v, col, frame).into_iter().rev() {
        let Some(d) = pr.drawing(col, g.frame) else { continue };
        let m = screen.mul(v.pegs.of(&g)).mul(pr.world(g.obj, g.frame as f32));
        let (t, w, h) = drawing_tex(ui, v, d, pr, (col, g.frame), if g.side == 0 { Tint::Before } else { Tint::After }, m);
        quad(p, t.id(), m, w, h, g.opacity);
    }
}

// ---------------------------------------------------------------- selection

pub fn vbox(v: &Vector, sel: &[usize]) -> Option<[Pt; 4]> {
    let mut b: Option<(f32, f32, f32, f32)> = None;
    for p in sel.iter().filter_map(|i| v.strokes.get(*i)).flat_map(|s| &s.pts) {
        b = Some(b.map_or((p[0], p[1], p[0], p[1]), |b| (b.0.min(p[0]), b.1.min(p[1]), b.2.max(p[0]), b.3.max(p[1]))));
    }
    b.map(|b| [(b.0, b.1), (b.2, b.1), (b.2, b.3), (b.0, b.3)])
}
/// Corners of the current selection in drawing space.
fn sel_box(st: &Studio) -> Option<[Pt; 4]> {
    if let Some((col, _, f)) = &st.view.float {
        let Some(d) = st.project.drawing(*col, st.frame) else { return None };
        let (w, h) = size_of(d, &st.project);
        let (x, y) = (f.x as f32, f.y as f32);
        let c = |a: f32, b: f32| { let q = f.m.apply(x + a, y + b); (q.0 - w / 2.0, q.1 - h / 2.0) };
        return Some([c(0.0, 0.0), c(f.w as f32, 0.0), c(f.w as f32, f.h as f32), c(0.0, f.h as f32)]);
    }
    match st.project.drawing(st.col, st.frame) { Some(Drawing::Vector(v)) => vbox(v, &st.view.selected), _ => None }
}
fn size_of(d: &Drawing, p: &Project) -> Pt {
    match d { Drawing::Raster(r) => (r.w as f32, r.h as f32), Drawing::Toonz(c) => (c.w as f32, c.h as f32), Drawing::Vector(_) => (p.width as f32, p.height as f32) }
}
/// Screen positions of the corners and of the rotation handle.
pub fn handles(b: [Pt; 4], m: Mat) -> ([Pos2; 4], Pos2) {
    let c = b.map(|p| pp(m, p));
    let mid = c[0] + (c[1] - c[0]) * 0.5;
    let center = c[0] + (c[2] - c[0]) * 0.5;
    let up = (mid - center).normalized();
    (c, mid + if up.is_finite() { up } else { vec2(0.0, -1.0) } * 22.0)
}
pub fn centroid(b: [Pt; 4]) -> Pt { ((b[0].0 + b[2].0) / 2.0, (b[0].1 + b[2].1) / 2.0) }

// ---------------------------------------------------------------- anchor point of the selection

/// On screen, the anchor point is taken this close, and snaps to the box this close.
const ANCHOR: f32 = 7.0;
fn pose_key(st: &Studio) -> (usize, Option<u32>, Vec<usize>) { (st.col, st.project.columns.get(st.col).and_then(|c| c.cell(st.frame)), st.view.selected.clone()) }
/// The anchor point placed for this selection, if any, and its angle.
fn posed(st: &Studio) -> (Option<Pt>, f32) { if st.view.pose.of == pose_key(st) { (st.view.pose.anchor, st.view.pose.turn) } else { (None, 0.0) } }
fn pose_mut(st: &mut Studio) -> &mut Pose {
    let of = pose_key(st);
    if st.view.pose.of != of { st.view.pose = Pose { of, ..Default::default() } }
    &mut st.view.pose
}
pub fn set_anchor(st: &mut Studio, p: Option<Pt>) { let s = pose_mut(st); (s.anchor, s.hub) = (p, None) }
/// Where the anchor point of the selection is, in drawing space.
pub fn anchor(st: &Studio) -> Option<Pt> { let b = sel_box(st)?; Some(posed(st).0.or(hub(st)).unwrap_or(centroid(b))) }
fn hub(st: &Studio) -> Option<Pt> { if st.view.pose.of == pose_key(st) { st.view.pose.hub } else { None } }
fn size(b: [Pt; 4]) -> Pt {
    let side = |f: fn(&Pt) -> f32| b.iter().map(f).fold(f32::MIN, f32::max) - b.iter().map(f).fold(f32::MAX, f32::min);
    (side(|p| p.0), side(|p| p.1))
}
/// For the Tool Properties: the anchor point, the size, the angle, and whether the anchor was placed.
pub fn pose(st: &Studio) -> Option<(Pt, Pt, f32, bool)> {
    let (own, turn) = posed(st);
    Some((anchor(st)?, size(sel_box(st)?), turn, own.is_some()))
}
/// Whether the anchor point can be taken at `at`. In the centre of a small selection it would be
/// in the way of moving it: it is neither shown nor taken there.
fn on_anchor(st: &Studio, local: Mat, at: Pos2) -> bool { shown_anchor(st, local).is_some_and(|a| a.distance(at) < ANCHOR + 1.0) }
fn shown_anchor(st: &Studio, local: Mat) -> Option<Pos2> {
    let c = sel_box(st)?.map(|p| pp(local, p));
    let room = c[0].distance(c[1]).min(c[1].distance(c[2])) > 48.0;
    (room || posed(st).0.is_some()).then(|| anchor(st).map(|a| pp(local, a))).flatten()
}
/// Put the anchor point under the pointer, or on the corner, middle of a side or centre near it.
fn place_anchor(st: &mut Studio, local: Mat, at: Pos2) {
    let Some(b) = sel_box(st) else { return };
    let mid = |a: Pt, b: Pt| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let far = |p: Pt| pp(local, p).distance(at);
    let spots = (0..4).flat_map(|i| [b[i], mid(b[i], b[(i + 1) % 4])]).chain([centroid(b)]);
    let near = spots.enumerate().filter(|(_, p)| far(*p) < ANCHOR).min_by(|x, y| far(x.1).total_cmp(&far(y.1)));
    set_anchor(st, match near { Some((8, _)) => None, Some((_, p)) => Some(p), None => Some(local.inverse().apply(at.x, at.y)) });
}
/// Inside what was drawn around the lifted pixels, beside them.
fn in_zone(st: &Studio, q: Pt) -> bool {
    let Some((col, _, f)) = &st.view.float else { return false };
    let Some(d) = st.project.drawing(*col, st.frame) else { return false };
    let (w, h) = size_of(d, &st.project);
    let p = f.m.inverse().apply(q.0 + w / 2.0, q.1 + h / 2.0);
    let z = f.zone;
    p.0 >= z[0] && p.0 < z[2] && p.1 >= z[1] && p.1 < z[3]
}
/// On a box so small that its corners would leave no room to move it.
fn on_small(c: [Pos2; 4], at: Pos2) -> bool {
    let small = c[0].distance(c[1]).min(c[1].distance(c[2])) < 36.0;
    small && (vt::inside(&c.map(|p| [p.x, p.y, 0.0]), at.x, at.y) || (0..4).any(|i| {
        let (a, d) = (c[i], c[(i + 1) % 4] - c[i]);
        let t = ((at - a).dot(d) / d.length_sq().max(1e-6)).clamp(0.0, 1.0);
        (a + d * t).distance(at) < 4.0
    }))
}
fn about(p: Pt, m: Mat) -> Mat { Mat::translate(p.0, p.1).mul(m).mul(Mat::translate(-p.0, -p.1)) }
/// Change the selection by a number, about its anchor point. `tuned` ends the change.
pub fn tune(st: &mut Studio, t: Tune) {
    let Some(p) = anchor(st) else { return };
    if !open_layer(st) { return }
    let (grab, m) = match t {
        Tune::Move(x, y) => (Grab::Move, Mat::translate(x, y)),
        Tune::Scale(x, y) => (Grab::Scale { pivot: p, corner: None }, about(p, Mat([x, 0.0, 0.0, y, 0.0, 0.0]))),
        Tune::Turn(a) => (Grab::Rotate { pivot: p }, about(p, Mat::rotate(a))),
    };
    if !m.0.iter().all(|v| v.is_finite()) { return }
    st.stop();
    transform(st, m);
    if let Tune::Turn(a) = t { turned(st, a, p) }
    let sum = st.view.tuning.take().map_or(Mat::ID, |t| t.1);
    st.view.tuning = Some((grab, m.mul(sum)));
}
pub fn tuned(st: &mut Studio) { if let Some((grab, sum)) = st.view.tuning.take() { transform_op(st, &grab, sum) } }
/// The selection turned by so many degrees about `c`.
fn turned(st: &mut Studio, by: f32, c: Pt) {
    let p = pose_mut(st);
    if p.anchor.is_none() { p.hub = Some(c) }
    p.turn = 180.0 - (180.0 - p.turn - by).rem_euclid(360.0);
}
fn flip(st: &mut Studio, upright: bool) {
    let Some(p) = anchor(st) else { st.status = "Select something in the drawing first".into(); return };
    if !open_layer(st) { return }
    st.stop();
    transform(st, about(p, if upright { Mat([1.0, 0.0, 0.0, -1.0, 0.0, 0.0]) } else { Mat([-1.0, 0.0, 0.0, 1.0, 0.0, 0.0]) }));
    let t = posed(st).1;
    turned(st, -2.0 * t, p);
}
pub fn flip_op(st: &mut Studio, upright: bool) {
    repeat::run(st, if upright { "Flip the selection vertically" } else { "Flip the selection horizontally" }, move |st| flip(st, upright))
}

/// Put floating pixels back into the drawing they came from.
pub fn drop_float(st: &mut Studio) {
    let Some(f) = st.view.float.take() else { return };
    st.view.float_tex = None;
    lay_float(&mut st.project, f);
}
/// Put lifted pixels down on their drawing, in the scene or in a copy of it.
pub fn lay_float(p: &mut crate::model::Project, (col, n, f): (usize, u32, Float)) {
    let Some(level) = p.columns.get(col).map(|c| c.level) else { return };
    match p.levels.get_mut(&level).and_then(|l| l.drawings.get_mut(&n)) {
        Some(d @ Drawing::Raster(_)) => if let Some(r) = d.edit_raster() { f.drop_raster(r) },
        Some(d @ Drawing::Toonz(_)) => if let Some(c) = d.edit_toonz() { f.drop_cm(c) },
        _ => {}
    }
}
fn set_float(ctx: &egui::Context, st: &mut Studio, f: Float) {
    let Some(n) = st.project.columns.get(st.col).and_then(|c| c.cell(st.frame)) else { return };
    let pal = st.palette();
    let pm = match &f.px {
        Pixels::Rgba(p) => crate::render::image(p),
        Pixels::Cm(px) => egui::ColorImage::from_rgba_premultiplied([f.w as usize, f.h as usize],
            &px.iter().flat_map(|p| Cm::color(*p, &pal)).collect::<Vec<u8>>()),
    };
    st.view.float_tex = Some(ctx.load_texture("float", pm, egui::TextureOptions::LINEAR));
    st.view.float = Some((st.col, n, f));
    st.view.pose = Pose::default();
}
/// Selections do not outlive the drawing or tool they belong to.
fn housekeeping(st: &mut Studio) {
    let cur = st.project.columns.get(st.col).and_then(|c| c.cell(st.frame));
    if st.view.float.as_ref().is_some_and(|f| st.tool != Tool::Select || f.0 != st.col || Some(f.1) != cur) { drop_float(st) }
    if st.tool != Tool::Select { st.view.selected.clear() }
    if !has_selection(st) { st.view.pose = Pose::default(); st.view.tuning = None }
    if st.tool != Tool::ControlPoint { st.view.cp = None }
    if st.tool != Tool::Bender { st.view.hinge = None }
    if st.tool != Tool::Type && st.view.text.is_some() { finish_text(st) }
    if let Some(Drawing::Vector(v)) = st.project.drawing(st.col, st.frame) {
        let n = v.strokes.len();
        st.view.selected.retain(|i| *i < n);
        if st.view.cp.is_some_and(|c| c.0 >= n) { st.view.cp = None }
    } else { st.view.selected.clear(); st.view.cp = None }
}
pub fn edit_selection(st: &mut Studio, sel: &[usize], act: u8, style: usize) {
    let Some(v) = vector(st) else { return };
    let top = v.strokes.iter().map(|s| s.group).max().unwrap_or(0) + 1;
    for i in sel {
        let Some(s) = v.strokes.get_mut(*i) else { continue };
        match act { 1 => s.style = style, 2 => s.group = top, 3 => s.group = 0, _ => {} }
    }
    if act >= 4 {
        let mut k = 0;
        let (a, b): (Vec<_>, Vec<_>) = v.strokes.drain(..).partition(|_| { k += 1; sel.contains(&(k - 1)) });
        let n = a.len();
        let total = n + b.len();
        v.strokes = match act { 4 => b.into_iter().chain(a).collect(), 5 => a.into_iter().chain(b).collect(), _ => b };
        let (own, hub) = (posed(st), hub(st));
        st.view.selected = match act { 4 => (total - n..total).collect(), 5 => (0..n).collect(), _ => vec![] };
        // The same strokes, numbered otherwise.
        let p = pose_mut(st);
        (p.anchor, p.turn, p.hub) = (own.0, own.1, hub);
    }
}
pub fn edit_node(st: &mut Studio, act: u8) {
    let Some((k, Some(n))) = st.view.cp else { return };
    let Some(s) = vector(st).and_then(|v| v.strokes.get_mut(k)).filter(|s| n < s.nodes.len()) else { return };
    match act {
        1 => {
            let d = &mut s.nodes[n];
            let t = [d.r[0] - d.l[0], d.r[1] - d.l[1]];
            let len = t[0].hypot(t[1]).max(1e-3);
            let (a, b) = (d.l[0].hypot(d.l[1]).max(len / 4.0), d.r[0].hypot(d.r[1]).max(len / 4.0));
            d.l = [-t[0] / len * a, -t[1] / len * a];
            d.r = [t[0] / len * b, t[1] / len * b];
            d.smooth = true;
        }
        2 => { s.nodes[n].l = [0.0; 2]; s.nodes[n].r = [0.0; 2]; s.nodes[n].smooth = false }
        _ if s.nodes.len() > 2 => { s.nodes.remove(n); st.view.cp = Some((k, None)) }
        _ => return,
    }
    if let Some(s) = vector(st).and_then(|v| v.strokes.get_mut(k)) { s.pts = vt::from_nodes(&s.nodes) }
}
fn vector(st: &mut Studio) -> Option<&mut Vector> { st.project.drawing_mut(st.col, st.frame)?.edit_vector() }
fn peek(st: &Studio) -> Option<&Vector> { match st.project.drawing(st.col, st.frame) { Some(Drawing::Vector(v)) => Some(v), _ => None } }

pub fn delete(st: &mut Studio) {
    if st.view.float.is_some() { st.view.float = None }
    else { let s = st.view.selected.clone(); edit_selection(st, &s, 6, 0) }
}
pub fn has_selection(st: &Studio) -> bool { st.view.float.is_some() || !st.view.selected.is_empty() }
pub fn copy(st: &mut Studio) {
    if let Some((_, _, f)) = &st.view.float { st.view.clip_f = Some(f.clone()); st.sheet.held(crate::timeline::Held::Canvas) }
    else if let Some(v) = peek(st) {
        let c = st.view.selected.iter().filter_map(|i| v.strokes.get(*i).cloned()).collect::<Vec<_>>();
        if !c.is_empty() { st.view.clip_v = c; st.sheet.held(crate::timeline::Held::Canvas) }
    }
}
/// Cut and paste as operations, for Ctrl + R.
pub fn cut(st: &mut Studio) { repeat::run(st, "Cut the selection", |st| { copy(st); delete(st) }) }
pub fn paste_op(ctx: &egui::Context, st: &mut Studio) { let ctx = ctx.clone(); repeat::run(st, "Paste", move |st| paste(&ctx, st)) }
pub fn paste(ctx: &egui::Context, st: &mut Studio) {
    drop_float(st);
    match st.active_kind() {
        Some(LevelKind::Vector) => {
            let c = st.view.clip_v.clone();
            if let Some(v) = target(st).and_then(|d| d.edit_vector()) {
                let n = v.strokes.len();
                v.strokes.extend(c);
                st.view.selected = (n..v.strokes.len()).collect();
            }
        }
        Some(k) => {
            let Some(f) = st.view.clip_f.clone() else { return };
            if matches!(f.px, Pixels::Cm(_)) != (k == LevelKind::Toonz) { st.status = "The copied pixels come from another level type".into(); return }
            if target(st).is_some() { set_float(ctx, st, f) }
        }
        None => {}
    }
}

// ---------------------------------------------------------------- overlay

fn overlay(ui: &Ui, st: &Studio, p: &egui::Painter, screen: Mat, resp: &egui::Response) {
    let f = st.frame as f32;
    let white = Line::new(1.0_f32, Color32::from_white_alpha(170));
    let dot = |q: Pos2, r: f32, c: Color32| { p.circle(q, r, c, Line::new(1.0_f32, Color32::BLACK)); };
    if matches!(st.tool, Tool::Animate) {
        if let Some(o) = st.project.object(st.obj) {
            let m = screen.mul(st.project.world(st.obj, f));
            p.add(Shape::line(corners(m, st.project.width as f32, st.project.height as f32), Line::new(1.0_f32, theme::accent())));
            let c = pp(m, (o.channels[CENTER_X].eval(f), o.channels[CENTER_Y].eval(f)));
            if matches!(st.opt.anim, AnimMode::All | AnimMode::Move | AnimMode::Rotate | AnimMode::Scale) { draw_gimbal(st, p, screen, resp) } else {
                p.circle_stroke(c, 6.0, Line::new(1.5_f32, theme::select()));
                p.line_segment([c - vec2(10.0, 0.0), c + vec2(10.0, 0.0)], Line::new(1.0_f32, theme::select()));
                p.line_segment([c - vec2(0.0, 10.0), c + vec2(0.0, 10.0)], Line::new(1.0_f32, theme::select()));
            }
            if o.channels[POS_X].animated() || o.channels[POS_Y].animated() {
                let (a, b) = st.project.play_range();
                let pts: Vec<Pos2> = (a..=b.min(a + 1000)).map(|i| pp(screen, rig::joint(&st.project, st.obj, i as f32))).collect();
                for q in &pts { p.circle_filled(*q, 1.5, theme::select()); }
                p.add(Shape::line(pts, Line::new(1.0_f32, theme::select().gamma_multiply(0.4))));
            }
        }
    }
    draw_typed(st, p);
    if st.tool == Tool::OutOfPeg { crate::pegs::overlay(st, p, screen, resp.hover_pos()) }
    if st.tool == Tool::Skeleton {
        for (a, b) in rig::bones(&st.project) {
            let (a, b) = (pp(screen, rig::joint(&st.project, a, f)), pp(screen, rig::joint(&st.project, b, f)));
            let d = b - a;
            let n = d.rot90().normalized() * (d.length() * 0.1).min(9.0);
            if n.is_finite() {
                let k = a + d * 0.15;
                p.add(Shape::convex_polygon(vec![a, k + n, b, k - n], Color32::from_rgba_unmultiplied(200, 200, 210, 90), Line::new(1.0_f32, Color32::from_gray(220))));
            }
        }
        for o in st.project.objects.iter().filter(|o| !matches!(o.kind, ObjKind::Camera | ObjKind::Group)) {
            let q = pp(screen, rig::joint(&st.project, o.id, f));
            dot(q, 5.0, if o.id == st.obj { theme::select() } else { Color32::from_gray(210) });
            if o.pinned { icons::paint(p, q + vec2(10.0, -10.0), 14.0, &ic::PINNED, theme::select()) }
            p.text(q + vec2(8.0, 4.0), egui::Align2::LEFT_TOP, &o.name, egui::FontId::proportional(10.0), Color32::from_gray(150));
        }
        if let (Some(Action::Link(id)), Some(q)) = (&st.view.act, resp.interact_pointer_pos()) {
            p.line_segment([pp(screen, rig::joint(&st.project, *id, f)), q], Line::new(2.0_f32, theme::select()));
        }
    }
    // A layer with a canvas of its own shows its edges.
    if let Some([w, h]) = st.project.columns.get(st.col).and_then(|c| st.project.levels.get(&c.level)).and_then(|l| l.frame) {
        let m = screen.mul(st.project.world(st.project.columns[st.col].obj, f));
        for s in corners(m, w as f32, h as f32).windows(2) { p.extend(Shape::dashed_line(s, Line::new(1.0_f32, theme::accent_hot()), 6.0, 4.0)); }
    }
    if let (Tool::Ruler, Some((a, b))) = (st.tool, st.view.ruler) {
        p.line_segment([pp(screen, a), pp(screen, b)], Line::new(1.5_f32, theme::select()));
        for q in [a, b] { dot(pp(screen, q), 3.0, theme::select()) }
    }
    let Some(c) = st.project.columns.get(st.col) else { return };
    let m = screen.mul(st.project.world(c.obj, f));
    if matches!(st.tool, Tool::Hook | Tool::Tracker) {
        if let (Some(l), Some(n)) = (st.project.levels.get(&c.level), c.cell(st.frame)) {
            for (id, h) in &l.hooks {
                let Some(q) = h.get(&n).map(|q| pp(m, (q[0], q[1]))) else { continue };
                p.circle_stroke(q, 6.0, Line::new(1.5_f32, theme::select()));
                p.line_segment([q - vec2(9.0, 0.0), q + vec2(9.0, 0.0)], Line::new(1.0_f32, theme::select()));
                p.line_segment([q - vec2(0.0, 9.0), q + vec2(0.0, 9.0)], Line::new(1.0_f32, theme::select()));
                p.text(q + vec2(8.0, -8.0), egui::Align2::LEFT_BOTTOM, id, egui::FontId::proportional(11.0), theme::select());
            }
        }
    }
    if let (Some((_, _, fl)), Some(t)) = (&st.view.float, &st.view.float_tex) {
        if let Some(d) = st.project.drawing(st.col, st.frame) {
            let (w, h) = size_of(d, &st.project);
            let k = m.mul(Mat::translate(-w / 2.0, -h / 2.0)).mul(fl.m).mul(Mat::translate(fl.x as f32 + fl.w as f32 / 2.0, fl.y as f32 + fl.h as f32 / 2.0));
            quad(p, t.id(), k, fl.w as f32, fl.h as f32, 1.0);
        }
    }
    if st.tool == Tool::Select {
        if let Some(v) = peek(st) {
            for s in st.view.selected.iter().filter_map(|i| v.strokes.get(*i)) {
                p.add(Shape::line(s.pts.iter().map(|q| pp(m, (q[0], q[1]))).collect(), Line::new(1.0_f32, theme::accent())));
            }
        }
        if let Some(b) = sel_box(st) {
            let (c, r) = handles(b, m);
            let mut l = c.to_vec();
            l.push(c[0]);
            p.add(Shape::line(l, Line::new(1.0_f32, theme::select())));
            p.line_segment([c[0] + (c[1] - c[0]) * 0.5, r], Line::new(1.0_f32, theme::select()));
            for q in c { p.rect(Rect::from_center_size(q, vec2(7.0, 7.0)), 0.0, theme::select(), Line::new(1.0_f32, Color32::BLACK)); }
            dot(r, 4.0, theme::select());
            if let Some(a) = shown_anchor(st, m) {
                for (w, c) in [(3.5_f32, Color32::from_black_alpha(150)), (1.5, theme::select())] {
                    p.circle_stroke(a, 5.0, Line::new(w, c));
                    for d in [vec2(1.0, 0.0), vec2(-1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, -1.0)] { p.line_segment([a + d * 5.0, a + d * 9.0], Line::new(w, c)); }
                }
            }
        }
    }
    if let (Tool::ControlPoint, Some((k, sel)), Some(v)) = (st.tool, st.view.cp, peek(st)) {
        if let Some(s) = v.strokes.get(k) {
            p.add(Shape::line(s.pts.iter().map(|q| pp(m, (q[0], q[1]))).collect(), Line::new(1.0_f32, theme::accent())));
            for (i, n) in s.nodes.iter().enumerate() {
                let q = pp(m, (n.p[0], n.p[1]));
                if sel == Some(i) {
                    for h in [n.l, n.r] {
                        let e = pp(m, (n.p[0] + h[0], n.p[1] + h[1]));
                        p.line_segment([q, e], Line::new(1.0_f32, Color32::from_rgb(220, 130, 190)));
                        dot(e, 3.5, Color32::from_rgb(220, 130, 190));
                    }
                }
                p.rect(Rect::from_center_size(q, vec2(6.0, 6.0)), 0.0, if sel == Some(i) { theme::select() } else { Color32::WHITE }, Line::new(1.0_f32, Color32::BLACK));
            }
        }
    }
    if let Some(t) = &st.view.text {
        let (colors, style) = if st.active_kind() == Some(LevelKind::Raster) { (vec![st.color], 0) } else { (st.project.column_colors(st.col, st.frame).into_owned(), st.style) };
        crate::text_tool::draw(p, t, &st.opt.look, &colors, style, m);
    }
    let local: Vec<Pos2> = st.view.poly.iter().map(|q| pp(m, *q)).collect();
    if !local.is_empty() {
        let mut l = local.clone();
        l.extend(resp.hover_pos());
        p.add(Shape::line(l, Line::new(1.5_f32, theme::select())));
        for q in local { dot(q, 3.0, theme::select()) }
    }
    if let Some((a, b)) = st.view.hinge { p.line_segment([pp(m, a), pp(m, b)], Line::new(2.0_f32, theme::select())); }
    let c = st.color;
    let col = Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]);
    match &st.view.act {
        Some(Action::Vector(pts)) => for w in vt::smooth_path(pts, 3.0 / m.factor().max(0.01)).windows(2) {
            let (a, b) = (pp(m, (w[0][0], w[0][1])), pp(m, (w[1][0], w[1][1])));
            let t = Line::new((w[0][2] * m.factor()).max(1.0), col);
            p.line_segment([a, b], t);
            p.circle_filled(b, t.width / 2.0, col);
        },
        Some(Action::Shape(a, b)) => { p.add(Shape::line(shape_points(&st.opt, *a, *b).iter().map(|q| pp(m, *q)).collect(), Line::new(1.5_f32, theme::select()))); }
        Some(Action::Region { pts, rect }) => {
            let l: Vec<Pos2> = outline(pts, *rect).iter().map(|q| pp(m, *q)).collect();
            p.add(Shape::closed_line(l, Line::new(1.0_f32, theme::select())));
        }
        Some(Action::Hinge(a, b)) => { p.line_segment([pp(m, *a), pp(m, *b)], Line::new(2.0_f32, theme::select())); }
        Some(Action::Tape(t)) => if let Some(q) = resp.interact_pointer_pos() { p.line_segment([pp(m, (t.1[0], t.1[1])), q], Line::new(1.5_f32, theme::select())); },
        _ => {}
    }
    let Some(pos) = resp.hover_pos() else { return };
    if turning(ui, st) || st.tool == Tool::Rotate {
        ui.ctx().set_cursor_icon(if matches!(st.view.act, Some(Action::Rotate)) { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
        return;
    }
    if st.tool == Tool::Tape {
        if let Some(v) = peek(st) {
            let (x, y) = m.inverse().apply(pos.x, pos.y);
            if let Some(t) = vt::tape_target(v, x, y, 12.0 / m.factor().max(0.01), st.opt.tape == TapeMode::EndToEnd) { p.circle_stroke(pp(m, (t.1[0], t.1[1])), 6.0, Line::new(2.0_f32, theme::select())); }
        }
    }
    let vector = !matches!(st.active_kind(), Some(LevelKind::Raster | LevelKind::Toonz));
    let d = match st.tool {
        Tool::Brush | Tool::Geometric if vector => st.opt.size,
        Tool::Eraser if st.opt.erase == Region::Normal => if vector { st.opt.size } else { st.active_brush().size },
        Tool::Brush | Tool::Geometric => st.active_brush().size,
        Tool::PaintBrush => st.opt.size,
        Tool::Finger => st.opt.finger,
        Tool::Pinch => st.opt.pinch * 2.0,
        Tool::Pump => st.opt.pump * 2.0,
        Tool::Magnet => st.opt.magnet * 1.4,
        Tool::Iron => st.opt.iron * 2.0,
        Tool::Tracker => st.opt.track,
        _ => 0.0,
    };
    // Hold B or E and move: the circle follows the size being set.
    if let Some(z) = st.sizing.as_ref().filter(|z| z.moved) {
        let r = (tool_size(st) * st.view.px / 2.0).max(1.0);
        p.circle_stroke(z.start, r, Line::new(3.0_f32, Color32::from_black_alpha(120)));
        p.circle_stroke(z.start, r, Line::new(1.5_f32, Color32::WHITE));
        p.circle_filled(z.start, 2.0, Color32::WHITE);
        let s = tool_size(st);
        let t = if s < 30.0 { format!("{} px", (s * 10.0).round() / 10.0) } else { format!("{s:.0} px") };
        let g = p.layout_no_wrap(t, egui::FontId::proportional(12.0), theme::on_accent());
        let tag = Rect::from_center_size(z.start + vec2(0.0, -r - 16.0), g.size() + vec2(14.0, 6.0));
        p.rect_filled(tag, 8.0, theme::accent());
        p.galley(tag.min + vec2(7.0, 3.0), g, theme::on_accent());
        return;
    }
    if d > 0.0 {
        let r = (d * m.factor() / 2.0).max(1.0);
        p.circle_stroke(pos, r, Line::new(1.0_f32, Color32::from_black_alpha(160)));
        p.circle_stroke(pos, r + 1.0, white);
    }
    ui.ctx().set_cursor_icon(match st.tool {
        Tool::Hand => egui::CursorIcon::Grab,
        Tool::Type => egui::CursorIcon::Text,
        Tool::Zoom => egui::CursorIcon::ZoomIn,
        Tool::Select if matches!(st.view.act, Some(Action::Anchor)) || (st.view.act.is_none() && on_anchor(st, m, pos)) => egui::CursorIcon::Move,
        Tool::Animate | Tool::Select | Tool::OutOfPeg => egui::CursorIcon::Default,
        _ => egui::CursorIcon::Crosshair,
    });
}

fn outline(pts: &[Pt], rect: bool) -> Vec<Pt> {
    match (pts.first(), pts.last()) {
        (Some(a), Some(b)) if rect => vec![*a, (b.0, a.1), *b, (a.0, b.1)],
        _ => pts.to_vec(),
    }
}
fn shape_points(o: &Opts, a: Pt, b: Pt) -> Vec<Pt> {
    let ring = |c: Pt, rx: f32, ry: f32, n: usize, t0: f32| -> Vec<Pt> {
        (0..=n).map(|i| { let t = t0 + i as f32 / n as f32 * std::f32::consts::TAU; (c.0 + t.cos() * rx, c.1 + t.sin() * ry) }).collect()
    };
    let r = (b.0 - a.0).hypot(b.1 - a.1);
    match o.shape {
        Geo::Rectangle => vec![a, (b.0, a.1), b, (a.0, b.1), a],
        Geo::Ellipse => ring(((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0), (b.0 - a.0).abs() / 2.0, (b.1 - a.1).abs() / 2.0, 72, 0.0),
        Geo::Circle => ring(a, r, r, 72, 0.0),
        Geo::Polygon => ring(a, r, r, o.sides as usize, (b.1 - a.1).atan2(b.0 - a.0)),
        Geo::Arc => {
            // Bulge perpendicular to the chord.
            let (cx, cy) = ((a.0 + b.0) / 2.0 + (b.1 - a.1) * 0.5, (a.1 + b.1) / 2.0 - (b.0 - a.0) * 0.5);
            (0..=32).map(|i| { let t = i as f32 / 32.0; let q = 1.0 - t; (q * q * a.0 + 2.0 * q * t * cx + t * t * b.0, q * q * a.1 + 2.0 * q * t * cy + t * t * b.1) }).collect()
        }
        Geo::Line | Geo::Polyline => vec![a, b],
    }
}

// ---------------------------------------------------------------- input

/// Positions and pressures received this frame, in order. Pen events carry a force; a mouse
/// paints at full pressure (or, with Simulate pressure on, a pressure read from its speed).
/// Pressure and speed never stand in for each other while a pen is in use.
fn samples(ui: &Ui, st: &mut Studio) -> Vec<(Pos2, f32)> {
    let out = read_samples(ui, st);
    // Pressure off for this tool: every sample at full pressure.
    if st.opt.pressure { out } else { out.into_iter().map(|(q, _)| (q, 1.0)).collect() }
}
/// Pressure for the first stamp of a stroke: this frame's last sample, else the pen's last
/// known pressure, else full.
fn first_pressure(ui: &Ui, st: &mut Studio) -> f32 {
    let now = ui.input(|i| i.time);
    let p = samples(ui, st).last().map(|s| s.1).or_else(|| st.view.pen.filter(|(t, _)| now - t < 0.5).map(|p| p.1)).unwrap_or(1.0);
    if st.opt.pressure { p } else { 1.0 }
}
/// Lean of the pen in the axes of the drawing, while a pen is what draws. `inv` goes from the
/// screen to the drawing. To be asked after the samples.
fn lean(ui: &Ui, view: &View, inv: Mat) -> Option<[f32; 2]> {
    let now = ui.input(|i| i.time);
    let t = view.pen.filter(|(at, _)| now - at < 0.5).and(view.tilt)?;
    let (o, q) = (inv.apply(0.0, 0.0), inv.apply(t[0], t[1]));
    let (x, y) = (q.0 - o.0, q.1 - o.1);
    // Turned and mirrored with the view, never scaled.
    let k = t[0].hypot(t[1]) / x.hypot(y).max(1e-6);
    Some([x * k, y * k])
}
fn read_samples(ui: &Ui, st: &mut Studio) -> Vec<(Pos2, f32)> {
    let (now, held, pen, moves, before, speed) = ui.input(|i| {
        // What came before the button went down is the pen on its way there, not the stroke.
        let start = i.events.iter().rposition(|e| matches!(e, Event::Touch { phase: egui::TouchPhase::Start, .. })).or_else(||
            i.events.iter().rposition(|e| matches!(e, Event::PointerButton { button: PointerButton::Primary, pressed: true, .. }))).unwrap_or(0);
        let moved = |e: &Event| match e { Event::PointerMoved(q) => Some(*q), _ => None };
        (
            i.time,
            i.pointer.any_down(),
            i.events[start..].iter().filter_map(|e| match e {
                // Lifting off reports no real pressure: not a sample.
                Event::Touch { pos, force, phase, .. } if !matches!(phase, egui::TouchPhase::End | egui::TouchPhase::Cancel) =>
                    Some((*pos, force.filter(|f| f.is_finite() && *f > 0.0).map(|f| f.min(1.0)))),
                _ => None,
            }).collect::<Vec<_>>(),
            i.events[start..].iter().filter_map(moved).collect::<Vec<_>>(),
            i.events[..start].iter().filter_map(moved).count(),
            i.pointer.velocity().length(),
        )
    });
    let known = st.view.pen.filter(|(t, _)| now - t < 0.5).map(|p| p.1);
    // A pen hovering over the tablet moves as touch events without a force: not samples.
    if pen.iter().any(|p| held || st.view.pressed || p.1.is_some()) {
        // A first touch may have no force: it takes the nearest known one.
        let near = known.or_else(|| pen.iter().find_map(|p| p.1));
        st.view.pen_src = if near.is_some() { "Windows Ink" } else { st.view.pen_src };
        return st.view.press(now, near, pen);
    }
    // Wintab: the pen moves the mouse, and its pressures come apart, as many as the tablet sent.
    let tab = std::mem::take(&mut st.view.wintab);
    let first = tab.iter().copied().find(|p| *p > 0.0);
    let out = if (held && first.is_some()) || (st.view.pressed && !tab.is_empty()) {
        st.view.pen_src = if cfg!(windows) { "Wintab" } else { "Pen tablet" };
        // Each move takes the packet at the same share of the frame, among all the moves that came
        // with those packets: also the ones before the stroke, and after its end.
        let n = before + moves.len() + st.view.later_moves;
        let at = |i: usize| tab[((before + i + 1) * tab.len()).div_ceil(n).saturating_sub(1).min(tab.len() - 1)];
        let v = moves.iter().enumerate().map(|(i, q)| (*q, Some(at(i)).filter(|p| *p > 0.0))).collect();
        let out = st.view.press(now, first.or(known), v);
        // Packets without a move still say how hard the pen presses.
        if let Some(p) = tab.iter().copied().rfind(|p| *p > 0.0) { st.view.pen = Some((now, p)) }
        out
    } else if !st.view.lifting.is_empty() {
        // Lifted, and nothing more from the tablet: still in the air.
        st.view.lifting.extend(moves);
        vec![]
    } else {
        let p = match known {
            // The pen is still down: its pressure stays for the whole stroke, however long it rests.
            Some(p) => { if held { st.view.pen = Some((now, p)) } p }
            None if st.simulate_pressure => (1.0 - speed / 2500.0).clamp(0.2, 1.0),
            None => 1.0,
        };
        moves.into_iter().map(|q| (q, p)).collect()
    };
    st.view.wintab = tab;
    out
}
impl View {
    /// Samples of a pen that tells its pressure. Once it has pressed, a sample without pressure is
    /// the pen leaving the tablet, though its button is still down: held back, and drawn only if
    /// the pen presses again before the stroke ends. `near` stands in until the first pressure.
    fn press(&mut self, now: f64, near: Option<f32>, from: Vec<(Pos2, Option<f32>)>) -> Vec<(Pos2, f32)> {
        let (mut out, mut last) = (vec![], near);
        for (q, f) in from {
            match f {
                Some(f) => {
                    let light = last.map_or(f, |l| l.min(f));
                    out.extend(self.lifting.drain(..).map(|q| (q, light)));
                    (self.pressed, last) = (true, Some(f));
                    out.push((q, f));
                }
                None if self.pressed => self.lifting.push(q),
                None => out.push((q, last.unwrap_or(1.0))),
            }
        }
        self.pen = last.map(|p| (now, p));
        out
    }
}
/// The same angle between -180 (left out) and 180 degrees.
fn half_turn(a: f32) -> f32 { 180.0 - (180.0 - a).rem_euclid(360.0) }
impl View {
    /// Turns the view to this angle about the middle of the sheet, which stays where it is.
    pub fn turn_to(&mut self, angle: f32) {
        let (sin, cos) = (angle - self.rot).to_radians().sin_cos();
        let v = self.sheet;
        self.sheet = vec2(v.x * cos - v.y * sin, v.x * sin + v.y * cos);
        self.pan += v - self.sheet;
        self.rot = half_turn(angle);
    }
    /// Follows the fingers: moved, zoomed and turned about their middle, `at` from the origin of `pan`.
    pub fn follow(&mut self, n: &crate::touch::Nav, at: Vec2) {
        if n.fit { self.whole(); return }
        let zoom = (self.zoom * n.zoom).clamp(0.02, 40.0);
        let k = zoom / self.zoom;
        let (sin, cos) = n.turn.sin_cos();
        let turned = |v: Vec2| vec2(v.x * cos - v.y * sin, v.x * sin + v.y * cos) * k;
        self.pan = at + turned(self.pan - at) + n.shift;
        self.sheet = turned(self.sheet);
        self.zoom = zoom;
        self.rot = half_turn(self.rot + n.turn.to_degrees());
        self.auto_fit = false;
    }
    /// Upright again. A drag that was turning the view ends there.
    pub fn upright(&mut self) {
        if matches!(self.act, Some(Action::Rotate)) { self.act = None }
        self.turn_to(0.0);
    }
}
/// The view is being turned, or a drag would turn it: Ctrl + Space held over the canvas.
fn turning(ui: &Ui, st: &Studio) -> bool {
    match st.view.act {
        Some(Action::Rotate) => true,
        Some(_) => false,
        None => st.view.hover && !ui.ctx().wants_keyboard_input() && ui.input(|i| i.key_down(Key::Space) && i.modifiers.ctrl && !i.modifiers.alt && !i.modifiers.shift),
    }
}
/// The compass rose: it turns with the canvas, under a mark that stays at the top. Its coloured
/// point is the top of the drawing. It lies on the middle of the sheet, or as near as the viewport
/// shows it whole.
fn rose(p: &egui::Painter, rect: Rect, at: Pos2, rot: f32) {
    let r = (rect.size().min_elem() * 0.24).clamp(36.0, 72.0);
    let room = Rect::from_center_size(rect.center(), (rect.size() - Vec2::splat(2.0 * r + 64.0)).max(Vec2::ZERO));
    let o = room.clamp(at);
    let dir = |deg: f32| Vec2::angled((rot + deg - 90.0).to_radians());
    p.circle_filled(o, r, theme::card().gamma_multiply(0.8));
    for i in 0..24 {
        let (a, long) = (dir(i as f32 * 15.0), if i % 6 == 0 { 0.11 } else { 0.05 });
        p.line_segment([o + a * r * 0.93, o + a * r * (0.93 - long)], Line::new(1.0_f32, if i % 6 == 0 { theme::soft() } else { theme::dim() }));
    }
    for i in 0..4 {
        let deg = i as f32 * 90.0;
        let c = if i == 0 { theme::accent_hot() } else { theme::dim() };
        p.add(Shape::convex_polygon(vec![o, o + dir(deg - 45.0) * r * 0.11, o + dir(deg) * r * 0.68, o + dir(deg + 45.0) * r * 0.11], c, Line::NONE));
    }
    let top = o - vec2(0.0, r + 3.0);
    p.add(Shape::convex_polygon(vec![top, top + vec2(-4.5, -7.0), top + vec2(4.5, -7.0)], theme::accent(), Line::NONE));
    let g = p.layout_no_wrap(turn_text(rot), egui::FontId::proportional(12.5), theme::text());
    let tag = Rect::from_center_size(o + vec2(0.0, r + 16.0), g.size() + vec2(14.0, 5.0));
    p.rect_filled(tag, 8.0, theme::card().gamma_multiply(0.8));
    p.galley(tag.min + vec2(7.0, 2.5), g, theme::text());
}
/// Whole angles without decimals, and never "-0".
fn turn_text(rot: f32) -> String { let a = (rot * 10.0).round() / 10.0 + 0.0; format!("{a}°") }
/// Zoom factor of one step of a Ctrl + middle drag: right and up zoom in.
pub fn zoom_drag(d: Vec2, speed: f32) -> f32 { ((d.x - d.y) * 0.006 * speed).exp() }
fn width(o: &Opts, pressure: f32) -> f32 { if o.pressure { o.size * (0.15 + 0.85 * pressure) } else { o.size } }
/// Drawing to edit, created when the cell is empty.
fn target(st: &mut Studio) -> Option<&mut Drawing> { st.project.ensure_drawing(st.col, st.frame, st.create_in_hold) }
#[cfg(test)]
pub fn target_for_test(st: &mut Studio, frame: usize) -> bool { st.frame = frame; target(st).is_some() }

fn input(ui: &mut Ui, st: &mut Studio, resp: &egui::Response, rect: Rect, screen: Mat) {
    if let Some(pos) = resp.hover_pos() {
        let (scroll, pinch, ctrl) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta(), i.modifiers.command));
        let nav = st.view.nav.take();
        if let Some(n) = nav { st.view.follow(&n, n.middle - rect.center()); ui.ctx().request_repaint() }
        let (scroll, pinch) = if st.view.fingers || nav.is_some() { (0.0, 1.0) } else { (scroll, pinch) };
        let speed = st.prefs.zoom_speed;
        let k = if pinch != 1.0 { pinch.powf(speed) } else if !ctrl { (scroll * 0.003 * speed).exp() } else { 1.0 };
        if k != 1.0 {
            let z = (st.view.zoom * k).clamp(0.02, 40.0);
            let o = pos - rect.center() - st.view.pan;
            st.view.pan -= o * (z / st.view.zoom - 1.0);
            st.view.zoom = z;
            st.view.auto_fit = false;
        }
    }
    if st.view.text.is_some() { type_text(ui, st) }
    let f = st.frame as f32;
    let obj = st.project.columns.get(st.col).map_or(0, |c| c.obj);
    let local = screen.mul(st.project.world(obj, f));
    st.view.px = local.factor().max(1e-4);
    let inv = local.inverse();
    let seen = ui.input(|i| i.pointer.latest_pos());
    if seen.is_some() { st.view.last_pos = seen }
    let pos = seen.or(st.view.last_pos).unwrap_or(rect.center());
    if resp.contains_pointer() && !ui.ctx().wants_keyboard_input() && st.view.text.is_none() {
        let (enter, esc) = ui.input_mut(|i| {
            let on = !st.view.poly.is_empty() || st.view.float.is_some();
            (on && i.consume_key(egui::Modifiers::NONE, Key::Enter), i.key_pressed(Key::Escape))
        });
        if enter { if st.view.poly.is_empty() { drop_float(st) } else { close_poly(ui, st) } }
        if esc { st.view.poly.clear(); st.view.hinge = None }
    }
    if modal_transform(ui, st, resp, screen, pos) { return }
    if resp.drag_started() && st.view.act.is_none() {
        let start = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
        st.view.trace = Trace::default();
        begin(ui, st, start, resp.drag_started_by(PointerButton::Primary), screen, local);
        (st.view.pressed, st.view.drawn) = (false, Some(start));
        st.view.lifting.clear();
    }
    if st.tool == Tool::OutOfPeg && resp.contains_pointer() && ui.input(|i| i.pointer.button_double_clicked(PointerButton::Primary)) { st.view.act = None; crate::pegs::double_click(st) }
    if st.tool == Tool::Select && resp.contains_pointer() && ui.input(|i| i.pointer.button_double_clicked(PointerButton::Primary)) && on_anchor(st, local, pos) { st.view.act = None; set_anchor(st, None) }
    let Some(mut act) = st.view.act.take() else { return };
    let (delta, dt, shift) = ui.input(|i| (i.pointer.delta(), i.stable_dt, i.modifiers.shift));
    let held = resp.dragged();
    let q = inv.apply(pos.x, pos.y);
    let pts = samples(ui, st);
    if let Some(l) = pts.last() { st.view.drawn = Some(l.0) }
    let end = st.view.drawn.map_or(q, |p| inv.apply(p.x, p.y));
    let pts: Vec<(Pt, f32)> = pts.into_iter().map(|(p, f)| (inv.apply(p.x, p.y), f)).collect();
    let drawn = matches!(act, Action::Raster(_) | Action::Inked(_) | Action::Vector(_) | Action::EraseVector);
    let (pts, dt) = if drawn { st.view.steady.follow(&pts, dt, !held) } else { (pts, dt) };
    let world = screen.inverse().apply(pos.x, pos.y);
    let key = st.prefs.auto_key;
    let (col, frame) = (st.col, st.frame);
    match &mut act {
        Action::Pan => { st.view.pan += delta; st.view.auto_fit = false }
        Action::Zoom => { st.view.zoom = (st.view.zoom * (delta.x * 0.01 * st.prefs.zoom_speed).exp()).clamp(0.02, 40.0); st.view.auto_fit = false }
        Action::ZoomAt(at) => {
            // Right or up zooms in, left or down out; the point under the start stays put.
            let z = (st.view.zoom * zoom_drag(delta, st.prefs.zoom_speed)).clamp(0.02, 40.0);
            let o = *at - rect.center() - st.view.pan;
            st.view.pan -= o * (z / st.view.zoom - 1.0);
            st.view.zoom = z;
            st.view.auto_fit = false;
        }
        Action::Rotate => {
            let c = rect.center() + st.view.pan + st.view.sheet;
            let (a, b) = (pos - delta - c, pos - c);
            if a.length() > 2.0 && b.length() > 2.0 { st.view.turn_to(st.view.rot + (b.angle() - a.angle()).to_degrees()) }
        }
        Action::Raster(stroke) => {
            let pal: Vec<[u8; 4]> = vec![];
            let Studio { project, view, .. } = &mut *st;
            let leant = lean(ui, view, inv);
            stroke.tilt(leant);
            view.trace.add(&pts, dt, leant, end);
            if let Some(d) = project.drawing_mut(col, frame) {
                let mut dirty: Option<brush_engine::Rect> = None;
                if let Drawing::Raster(r) = &mut *d {
                    let r = Arc::make_mut(r);
                    let (ox, oy) = (r.w as f32 / 2.0, r.h as f32 / 2.0);
                    for (s, pr) in &pts {
                        let b = stroke.add(r.px.edit(), s.0 + ox, s.1 + oy, *pr, dt / pts.len() as f32);
                        dirty = Some(dirty.map_or(b, |a| a.union(b)));
                    }
                    if !held {
                        let b = stroke.finish(r.px.edit(), end.0 + ox, end.1 + oy);
                        dirty = Some(dirty.map_or(b, |a| a.union(b)));
                    }
                }
                if let Some(r) = dirty.filter(|r| !r.is_empty()) { view.tex.patch(d, r, &pal) }
            }
        }
        Action::Toonz { last, op } => {
            let k = 1.0 / (1.0 + st.opt.smooth * 0.15);
            let pal = st.project.column_colors(col, frame).into_owned();
            let Studio { project, view, opt, .. } = &mut *st;
            if let Some(d) = project.drawing_mut(col, frame) {
                let mut dirty: Option<brush_engine::Rect> = None;
                if let Drawing::Toonz(c) = &mut *d {
                    let c = Arc::make_mut(c);
                    let (ox, oy) = (c.w as f32 / 2.0, c.h as f32 / 2.0);
                    for (s, pr) in &pts {
                        let w = if op.paint || op.erase { opt.size } else { width(opt, *pr) };
                        let k = relax(k, (s.0 + ox - last[0]).hypot(s.1 + oy - last[1]), dt / pts.len() as f32);
                        let to = [last[0] + (s.0 + ox - last[0]) * k, last[1] + (s.1 + oy - last[1]) * k, last[2] + (w - last[2]) * 0.5];
                        view.trace.sweeps.push((from_corner(*last, ox, oy), from_corner(to, ox, oy)));
                        let b = c.sweep(*last, to, op.hard, &|p, a| op.apply(p, a));
                        *last = to;
                        dirty = Some(dirty.map_or(b, |a| a.union(b)));
                    }
                }
                if let Some(r) = dirty.filter(|r| !r.is_empty()) { view.tex.patch(d, r, &pal) }
            }
        }
        Action::Inked(ink) => {
            let pal = st.project.column_colors(col, frame).into_owned();
            let Studio { project, view, .. } = &mut *st;
            let leant = lean(ui, view, inv);
            ink.stroke.tilt(leant);
            view.trace.end = end;
            if let Some(d) = project.drawing_mut(col, frame) {
                let mut dirty: Option<brush_engine::Rect> = None;
                if let Drawing::Toonz(c) = &mut *d {
                    let c = Arc::make_mut(c);
                    let (ox, oy) = (c.w as f32 / 2.0, c.h as f32 / 2.0);
                    let step = dt / pts.len() as f32;
                    for (s, pr) in &pts {
                        view.trace.pts.push((*s, *pr, step, leant));
                        let b = ink.add(c, s.0 + ox, s.1 + oy, *pr, step);
                        dirty = Some(dirty.map_or(b, |a| a.union(b)));
                    }
                    if !held {
                        let b = ink.finish(c, end.0 + ox, end.1 + oy);
                        dirty = Some(dirty.map_or(b, |a| a.union(b)));
                    }
                }
                if let Some(r) = dirty.filter(|r| !r.is_empty()) { view.tex.patch(d, r, &pal) }
            }
        }
        Action::Vector(v) => {
            for (s, pr) in &pts {
                let w = width(&st.opt, *pr);
                let Some(l) = v.last().copied() else { break };
                let n = [s.0, s.1, l[2] + (w - l[2]) * 0.4];
                if vt::dist(n, l) > 1.0 { v.push(n) }
            }
        }
        Action::EraseVector => {
            erase_vector(st, &pts);
            st.view.trace.add(&pts, dt, None, end);
        }
        Action::Region { pts: r, rect } => if *rect { r.truncate(1); r.push(q) } else { r.extend(pts.iter().map(|p| p.0)) },
        Action::Shape(a, b) => {
            *b = q;
            if shift {
                let (dx, dy) = (q.0 - a.0, q.1 - a.1);
                let s = dx.abs().max(dy.abs());
                *b = if st.opt.shape == Geo::Line { let t = (dy.atan2(dx) / (std::f32::consts::PI / 12.0)).round() * std::f32::consts::PI / 12.0; let l = dx.hypot(dy); (a.0 + t.cos() * l, a.1 + t.sin() * l) }
                    else { (a.0 + s * dx.signum(), a.1 + s * dy.signum()) };
            }
        }
        Action::Gimbal(x) => apply_xform(st, screen, x, pos),
        Action::Animate { last, .. } => { animate(st, screen, *last, pos); *last = pos }
        Action::Transform { grab, last, sum } => {
            let m = match grab {
                Grab::Move => Mat::translate(q.0 - last.0, q.1 - last.1),
                Grab::Rotate { pivot } => {
                    let a = (q.1 - pivot.1).atan2(q.0 - pivot.0) - (last.1 - pivot.1).atan2(last.0 - pivot.0);
                    turned(st, a.to_degrees(), *pivot);
                    about(*pivot, Mat::rotate(a.to_degrees()))
                }
                Grab::Scale { pivot, .. } => {
                    let s = |a: f32, b: f32, c: f32| { let d = b - c; if d.abs() < 1.0 { 1.0 } else { let k = (a - c) / d; if k.abs() < 0.02 { 1.0 } else { k } } };
                    let (mut sx, mut sy) = (s(q.0, last.0, pivot.0), s(q.1, last.1, pivot.1));
                    if shift { let k = ((q.0 - pivot.0).hypot(q.1 - pivot.1) / (last.0 - pivot.0).hypot(last.1 - pivot.1).max(1.0)).max(0.02); sx = k; sy = k }
                    about(*pivot, Mat([sx, 0.0, 0.0, sy, 0.0, 0.0]))
                }
            };
            *last = q;
            *sum = m.mul(*sum);
            transform(st, m);
        }
        // Only once it moves: a press on the anchor alone leaves it where it is.
        Action::Anchor => if delta != Vec2::ZERO { place_anchor(st, local, pos) },
        Action::Cp { stroke, node, part } => {
            let (k, n, part) = (*stroke, *node, *part);
            if let Some(s) = vector(st).and_then(|v| v.strokes.get_mut(k)).filter(|s| n < s.nodes.len()) {
                let looped = s.nodes.len() > 2 && vt::dist(s.nodes[0].p, s.nodes[s.nodes.len() - 1].p) < 0.5;
                let last = s.nodes.len() - 1;
                let d = &mut s.nodes[n];
                match part {
                    0 => {
                        d.p = [q.0, q.1, d.p[2]];
                        // Both ends of a closed line move together.
                        if looped && (n == 0 || n == last) { let p = s.nodes[n].p; let o = last - n; s.nodes[o].p = [p[0], p[1], s.nodes[o].p[2]] }
                    }
                    _ => {
                        let h = [q.0 - d.p[0], q.1 - d.p[1]];
                        let (this, other) = if part == 1 { (&mut d.l, &mut d.r) } else { (&mut d.r, &mut d.l) };
                        *this = h;
                        if d.smooth {
                            let (a, b) = (h[0].hypot(h[1]).max(1e-3), other[0].hypot(other[1]));
                            *other = [-h[0] / a * b, -h[1] / a * b];
                        }
                    }
                }
                s.pts = vt::from_nodes(&s.nodes);
            }
        }
        Action::Pinch { stroke, orig, s0, start } => {
            let (r, c) = (st.opt.pinch, st.opt.corner);
            let pts = vt::pinch(orig, *s0, (q.0 - start.0, q.1 - start.1), r, c);
            let k = *stroke;
            if let Some(s) = vector(st).and_then(|v| v.strokes.get_mut(k)) { s.pts = pts; s.nodes.clear() }
        }
        Action::Pump { stroke, orig, s0, y } => {
            let pts = vt::pump(orig, *s0, (*y - pos.y) * 0.25, st.opt.pump);
            let k = *stroke;
            if let Some(s) = vector(st).and_then(|v| v.strokes.get_mut(k)) { s.pts = pts; s.nodes.clear() }
        }
        Action::FillDrag { last } => {
            // Samples about every pixel and a half along the sweep, so no small area is jumped over.
            let l = *last;
            let n = ((q.0 - l.0).hypot(q.1 - l.1) / 1.5).ceil() as usize;
            if n > 0 {
                let fs = frames(st);
                // The other layers do not change during the sweep: their lines are gathered once.
                let walls: Vec<_> = fs.iter().map(|f| barrier(st, *f)).collect();
                for i in 1..=n {
                    let t = i as f32 / n as f32;
                    let p = (l.0 + (q.0 - l.0) * t, l.1 + (q.1 - l.1) * t);
                    for (fr, w) in fs.iter().zip(&walls) { sweep_fill(st, *fr, p, w.as_ref()) }
                    st.view.trace.pts.push((p, 1.0, 0.0, None));
                }
                *last = q;
            }
        }
        Action::Magnet { last } => {
            let (l, r) = (*last, st.opt.magnet);
            if (q.0 - l.0).hypot(q.1 - l.1) > 1.0 {
                if let Some(v) = vector(st) { vt::magnet(v, l, (q.0 - l.0, q.1 - l.1), r) }
                *last = q;
            }
        }
        Action::Iron { stroke } => {
            let (k, r) = (*stroke, st.opt.iron);
            if let Some(s) = vector(st).and_then(|v| v.strokes.get_mut(k)) { vt::iron(&mut s.pts, q, r); s.nodes.clear() }
        }
        Action::Hinge(_, b) => *b = q,
        Action::Bend { a, b, orig, start } => {
            let c = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            let ang = (q.1 - c.1).atan2(q.0 - c.0) - (start.1 - c.1).atan2(start.0 - c.0);
            let side = ((b.0 - a.0) * (start.1 - a.1) - (b.1 - a.1) * (start.0 - a.0)).signum();
            let out = vt::bend(orig, *a, *b, ang, side);
            if let Some(v) = vector(st) { v.strokes = out }
        }
        Action::Joint(id) => rig::set_joint(&mut st.project, *id, f, world, key),
        Action::Bone { id, last, slide } => {
            let parent = st.project.above(*id, f);
            let c = rig::joint(&st.project, *id, f);
            let (a, b) = (parent.inverse().apply(last.0, last.1), parent.inverse().apply(world.0, world.1));
            let c = parent.inverse().apply(c.0, c.1);
            if let Some(o) = st.project.object_mut(*id) {
                if *slide { for (k, d) in [(POS_X, b.0 - a.0), (POS_Y, b.1 - a.1)] { let v = o.channels[k].base(f) + d; o.channels[k].put(f, v, key) } }
                else {
                    let mut d = ((b.1 - c.1).atan2(b.0 - c.0) - (a.1 - c.1).atan2(a.0 - c.0)).to_degrees();
                    if d > 180.0 { d -= 360.0 }
                    if d < -180.0 { d += 360.0 }
                    let v = o.channels[ROT].base(f) + d;
                    o.channels[ROT].put(f, v, key);
                }
            }
            *last = world;
        }
        Action::Ik { id, grabbed } => rig::ik(&mut st.project, *id, *grabbed, world, f, key),
        Action::Hook(h) => set_hook(st, *h, Some(q)),
        Action::Ruler(a) => st.view.ruler = Some((*a, world)),
        Action::Peg(d) => {
            if ui.input(|i| i.key_pressed(Key::Escape)) { crate::pegs::cancel(st, d); return }
            crate::pegs::drag(st, d, world, shift);
        }
        Action::Tape(_) | Action::Link(_) => {}
    }
    ui.ctx().request_repaint();
    if held { st.view.act = Some(act); return }
    match act {
        Action::Vector(p) => finish_vector(st, p),
        Action::Shape(a, b) => if (b.0 - a.0).hypot(b.1 - a.1) > 1.0 { let p = shape_points(&st.opt, a, b); shape(st, p) },
        Action::Raster(_) => traced(st, LevelKind::Raster, lay_raster),
        Action::Inked(ink) => { let op = ink.op; traced(st, LevelKind::Toonz, move |st, t| lay_inked(st, t, op)) }
        Action::Toonz { op, .. } if st.tool != Tool::Finger => traced(st, LevelKind::Toonz, move |st, t| lay_sweeps(st, t, op)),
        Action::EraseVector => {
            let (size, pressure, only) = (st.opt.size, st.opt.pressure, st.opt.erase_selective);
            traced(st, LevelKind::Vector, move |st, t| {
                let at: Vec<(Pt, f32)> = t.pts.iter().map(|p| (p.0, p.1)).collect();
                let mine = (st.opt.size, st.opt.pressure, st.opt.erase_selective);
                (st.opt.size, st.opt.pressure, st.opt.erase_selective) = (size, pressure, only);
                erase_vector(st, &at);
                (st.opt.size, st.opt.pressure, st.opt.erase_selective) = mine;
            })
        }
        Action::FillDrag { .. } => {
            let at: Vec<Pt> = st.view.trace.pts.iter().map(|p| p.0).collect();
            repeat::did(st, "Fill", move |st| if open_layer(st) { fill_along(st, &at) })
        }
        Action::Gimbal(x) => repeat::transformed(st, x.obj, &x.before),
        Action::Animate { obj, before, .. } => if st.opt.anim == AnimMode::Shear { repeat::transformed(st, obj, &before) },
        Action::Transform { grab, sum, .. } => transform_op(st, &grab, sum),
        Action::Region { pts, rect } => {
            let poly = outline(&pts, rect);
            let size = poly.iter().fold((f32::MAX, f32::MIN, f32::MAX, f32::MIN), |b, p| (b.0.min(p.0), b.1.max(p.0), b.2.min(p.1), b.3.max(p.1)));
            if size.1 - size.0 > 2.0 && size.3 - size.2 > 2.0 { apply_region(ui, st, poly) } else { click_select(ui, st, q, local) }
        }
        Action::Hinge(a, b) => if (b.0 - a.0).hypot(b.1 - a.1) > 4.0 { st.view.hinge = Some((a, b)) },
        Action::Bend { .. } => st.view.hinge = None,
        Action::Iron { stroke } => if let Some(s) = vector(st).and_then(|v| v.strokes.get_mut(stroke)) { s.pts = vt::simplify(&s.pts, 0.15) },
        Action::Magnet { .. } => if let Some(v) = vector(st) { for s in &mut v.strokes { if s.nodes.is_empty() { s.pts = vt::simplify(&s.pts, 0.1) } } },
        Action::Tape(a) => {
            let tol = 12.0 / local.factor().max(0.01);
            let o = (st.opt.tape, st.opt.tape_join, st.opt.tape_smooth);
            let b = peek(st).and_then(|v| vt::tape_target(v, q.0, q.1, tol, o.0 == TapeMode::EndToEnd));
            if let (Some(b), Some(v)) = (b.filter(|b| vt::dist(b.1, a.1) > 0.01), vector(st)) { vt::tape(v, a, b, o.1, o.2) }
        }
        Action::Link(id) => {
            let to = rig::pick(&st.project, world.0, world.1, f).filter(|b| b.1 * screen.factor() < 16.0).map(|b| b.0);
            if to != Some(id) && !rig::parent_keep(&mut st.project, id, to, f, key) { st.status = "That link would create a loop".into() }
        }
        Action::Cp { .. } | Action::Pinch { .. } | Action::Pump { .. } => {}
        _ => {}
    }
}

fn begin(ui: &Ui, st: &mut Studio, start: Pos2, primary: bool, screen: Mat, local: Mat) {
    let (space, alt, ctrl, shift, middle, double) = ui.input(|i| (
        i.key_down(Key::Space), i.modifiers.alt, i.modifiers.ctrl, i.modifiers.shift, i.pointer.button_down(PointerButton::Middle),
        i.pointer.button_double_clicked(PointerButton::Primary),
    ));
    if middle && (ctrl || ui.input(|i| i.modifiers.command)) { st.view.act = Some(Action::ZoomAt(start)); return }
    if space && ctrl && !alt && !shift { st.view.act = Some(Action::Rotate); return }
    if middle || space || st.tool == Tool::Hand { st.view.act = Some(Action::Pan); return }
    if !primary { return }
    let f = st.frame as f32;
    let world = screen.inverse().apply(start.x, start.y);
    match st.tool {
        Tool::Zoom => { st.view.act = Some(Action::Zoom); return }
        Tool::Rotate => { st.view.act = Some(Action::Rotate); return }
        Tool::Ruler => { st.view.act = Some(Action::Ruler(world)); return }
        Tool::OutOfPeg => { st.view.act = crate::pegs::press(st, start, screen).map(Action::Peg); return }
        Tool::StylePicker if st.opt.pick_image => { pick_rgb(st, world); return }
        Tool::Animate => {
            let hit = match st.opt.anim {
                AnimMode::All => gimbal(st, screen).and_then(|g| g.hit(start)),
                AnimMode::Move => Some(Part::Free),
                AnimMode::Rotate => Some(Part::Rot),
                AnimMode::Scale => Some(Part::Scale),
                _ => None,
            };
            let on_handle = st.opt.anim == AnimMode::All && hit.is_some();
            if st.opt.auto_select && !on_handle { auto_select(st, screen, start) }
            if let Some(part) = hit.or((st.opt.anim == AnimMode::All).then_some(Part::Free)) {
                if let Some(x) = start_xform(st, screen, part, start) { st.view.act = Some(Action::Gimbal(x)) }
                return;
            }
            let before = st.project.object(st.obj).map_or(vec![], |o| o.channels.clone());
            st.view.act = Some(Action::Animate { last: start, obj: st.obj, before });
            return;
        }
        Tool::Skeleton => { skeleton(st, world, screen, ctrl, shift, f); return }
        _ => {}
    }
    if !open_layer(st) { return }
    let Some(kind) = st.active_kind() else { return };
    if !st.tool.works_on(Some(kind)) { st.status = format!("{} does not work on this level type", st.tool.name()); return }
    let q = local.inverse().apply(start.x, start.y);
    let tol = 8.0 / local.factor().max(0.01);
    if st.tool == Tool::StylePicker || (alt && matches!(st.tool, Tool::Brush | Tool::Fill | Tool::PaintBrush | Tool::Geometric)) { pick_style(st, q); return }
    st.stop();
    let pressure = first_pressure(ui, st);
    // Region gestures shared by selection, eraser and fill.
    let mode = match st.tool {
        Tool::Select => st.opt.select,
        Tool::Eraser => st.opt.erase,
        Tool::Fill => st.opt.fill,
        Tool::Tape if kind == LevelKind::Vector && st.opt.tape_rect => Region::Rect,
        Tool::Tape if kind != LevelKind::Vector => Region::Rect,
        Tool::Geometric if st.opt.shape == Geo::Polyline => Region::Polyline,
        _ => Region::Normal,
    };
    if st.tool == Tool::Select {
        if let Some(b) = sel_box(st) {
            let (c, r) = handles(b, local);
            // Alt: the anchor point comes to the pointer.
            if alt { place_anchor(st, local, start) }
            if alt || on_anchor(st, local, start) { st.view.act = Some(Action::Anchor); return }
            let own = posed(st).0;
            let grab = if r.distance(start) < 9.0 { Some(Grab::Rotate { pivot: anchor(st).unwrap_or(centroid(b)) }) }
                else if !shift && on_small(c, start) { Some(Grab::Move) }
                else if let Some(i) = (0..4).find(|i| c[*i].distance(start) < 9.0) {
                    // From the opposite corner, or from the anchor point once it was placed.
                    let o = (i + 2) % 4;
                    Some(Grab::Scale { pivot: own.unwrap_or(b[o]), corner: own.is_none().then_some(o) })
                }
                else if !shift && (vt::inside(&b.map(|p| [p.0, p.1, 0.0]), q.0, q.1) || in_zone(st, q)) { Some(Grab::Move) } else { None };
            if let Some(grab) = grab { st.view.act = Some(Action::Transform { grab, last: q, sum: Mat::ID }); return }
        }
        drop_float(st);
    }
    match mode {
        Region::Polyline => {
            if double && st.view.poly.len() > 1 { close_poly(ui, st) } else { st.view.poly.push(q) }
            return;
        }
        Region::Rect | Region::Freehand => { st.view.act = Some(Action::Region { pts: vec![q], rect: mode == Region::Rect }); return }
        Region::Normal => {}
    }
    st.view.steady = Steady::new(smoothing(st, kind), q, pressure, st.view.zoom);
    match (st.tool, kind) {
        (Tool::Brush | Tool::Eraser | Tool::PaintBrush | Tool::Finger, LevelKind::Raster) => {
            // Steadied before it reaches the engine.
            let brush = Brush { smoothing: 0.0, ..raster_brush(st) };
            let color = st.color;
            let leant = lean(ui, &st.view, local.inverse());
            st.view.trace.start(&brush, q, pressure, leant);
            let Some(r) = target(st).and_then(|d| d.edit_raster()) else { return };
            let mut stroke = Stroke::new(&brush, color, r.w, r.h, &r.px.full());
            let (ox, oy) = (r.w as f32 / 2.0, r.h as f32 / 2.0);
            stroke.tilt(leant);
            stroke.add(r.px.edit(), q.0 + ox, q.1 + oy, pressure, 0.016);
            st.view.act = Some(Action::Raster(stroke));
        }
        (Tool::Finger, LevelKind::Toonz) => {
            // On indexed levels the finger pushes the ink style under the cursor.
            let Some(Drawing::Toonz(c)) = st.project.drawing(st.col, st.frame) else { return };
            let (ox, oy) = (c.w as f32 / 2.0, c.h as f32 / 2.0);
            let ink = c.at((q.0 + ox) as i32, (q.1 + oy) as i32).map_or(0, |p| rt::unpack(p).0);
            let op = Cmop { erase: ink == 0, paint: false, target: Target::Lines, style: ink, only: None, hard: 0.6, lock: false, under: false };
            let size = st.opt.finger;
            if let Some(c) = target(st).and_then(|d| d.edit_toonz()) { c.disc(q.0 + ox, q.1 + oy, size / 2.0, 0.6, &|p, a| op.apply(p, a)); }
            st.view.act = Some(Action::Toonz { last: [q.0 + ox, q.1 + oy, size], op });
        }
        (Tool::Brush | Tool::Eraser, LevelKind::Toonz) => {
            // The selected preset, laid in the current palette style.
            let brush = CmStroke::brush(Brush { smoothing: 0.0, ..raster_brush(st) });
            let leant = lean(ui, &st.view, local.inverse());
            st.view.trace.start(&brush, q, pressure, leant);
            let o = &st.opt;
            let style = st.style as u32 + 1;
            let erase = st.tool == Tool::Eraser;
            let op = Cmop {
                erase, paint: false, target: if erase { o.erase_target } else { o.paint_target }, style,
                only: if erase { o.erase_selective.then_some(style) } else { None },
                hard: o.hardness, lock: o.lock_alpha, under: o.under,
            };
            let Some(c) = target(st).and_then(|d| d.edit_toonz()) else { return };
            let mut ink = CmStroke::new(&brush, c, op);
            let (ox, oy) = (c.w as f32 / 2.0, c.h as f32 / 2.0);
            ink.stroke.tilt(leant);
            ink.add(c, q.0 + ox, q.1 + oy, pressure, 0.016);
            st.view.act = Some(Action::Inked(Box::new(ink)));
        }
        (Tool::PaintBrush, LevelKind::Toonz) => {
            let o = &st.opt;
            let style = st.style as u32 + 1;
            let (erase, paint) = (st.tool == Tool::Eraser, st.tool == Tool::PaintBrush);
            let op = Cmop {
                erase, paint, target: if erase { o.erase_target } else { o.paint_target }, style,
                only: if erase { o.erase_selective.then_some(style) } else if paint { o.fill_selective.then_some(0) } else { None },
                hard: o.hardness, lock: o.lock_alpha, under: o.under,
            };
            let w = if erase || paint { o.size } else { width(o, pressure) };
            let Some(c) = target(st).and_then(|d| d.edit_toonz()) else { return };
            let last = [q.0 + c.w as f32 / 2.0, q.1 + c.h as f32 / 2.0, w];
            c.disc(last[0], last[1], w / 2.0, op.hard, &|p, a| op.apply(p, a));
            st.view.trace.sweeps.push(([q.0, q.1, w], [q.0, q.1, w]));
            st.view.act = Some(Action::Toonz { last, op });
        }
        (Tool::Brush, LevelKind::Vector) => { let w = width(&st.opt, pressure); st.view.act = Some(Action::Vector(vec![[q.0, q.1, w]])) }
        (Tool::Eraser, LevelKind::Vector) => { erase_vector(st, &[(q, pressure)]); st.view.trace.pts.push((q, pressure, 0.0, None)); st.view.act = Some(Action::EraseVector) }
        (Tool::Geometric, _) => st.view.act = Some(Action::Shape(q, q)),
        (Tool::Type, _) => {
            let Studio { view, opt, .. } = &mut *st;
            if !view.text.as_mut().is_some_and(|t| t.click(&opt.look, q)) { finish_text(st); st.view.text = Some(crate::text_tool::Typing::new(q)) }
        }
        (Tool::Fill, _) => { for fr in frames(st) { fill(st, fr, q) } st.view.trace.pts.push((q, 1.0, 0.0, None)); st.view.act = Some(Action::FillDrag { last: q }) }
        (Tool::ControlPoint, _) => control_point(st, q, local, start, ctrl, tol),
        (Tool::Pinch | Tool::Pump | Tool::Iron | Tool::Cutter, _) => {
            let Some(v) = peek(st) else { return };
            let Some(h) = vt::nearest(v, q.0, q.1).filter(|h| h.d < tol * 3.0 + v.strokes[h.stroke].pts[h.seg][2] / 2.0) else { return };
            let orig = v.strokes[h.stroke].pts.clone();
            let s0 = vt::arc(&orig, h);
            let stroke = h.stroke;
            match st.tool {
                Tool::Pinch => st.view.act = Some(Action::Pinch { stroke, orig, s0, start: q }),
                Tool::Pump => st.view.act = Some(Action::Pump { stroke, orig, s0, y: start.y }),
                Tool::Iron => {
                    let step = (st.opt.iron / 8.0).max(1.0);
                    if let Some(v) = vector(st) { v.strokes[stroke].pts = vt::densify(&orig, step) }
                    st.view.act = Some(Action::Iron { stroke });
                }
                _ => { let snap = st.opt.cut_snap; if let Some(v) = vector(st) { vt::cut(v, h, snap) } }
            }
        }
        (Tool::Magnet, _) => st.view.act = Some(Action::Magnet { last: q }),
        (Tool::Bender, _) => match (st.view.hinge, peek(st)) {
            (Some((a, b)), Some(v)) => { let orig = v.clone(); st.view.act = Some(Action::Bend { a, b, orig, start: q }) }
            _ => st.view.act = Some(Action::Hinge(q, q)),
        },
        (Tool::Tape, _) => {
            let only_end = st.opt.tape != TapeMode::LineToLine;
            st.view.act = peek(st).and_then(|v| vt::tape_target(v, q.0, q.1, tol * 1.5, only_end)).map(Action::Tape);
        }
        (Tool::Hook, _) => {
            let (level, n) = (c_level(st), st.project.columns[st.col].cell(st.frame));
            let (Some(l), Some(n)) = (st.project.levels.get(&level), n) else { st.status = "Hooks need a drawing in this cell".into(); return };
            let hit = l.hooks.iter().find(|(_, h)| h.get(&n).is_some_and(|p| (p[0] - q.0).hypot(p[1] - q.1) < tol * 1.3)).map(|h| *h.0);
            match hit {
                Some(h) if ctrl => set_hook(st, h, None),
                Some(h) => st.view.act = Some(Action::Hook(h)),
                None => {
                    // Continue a hook that has no position on this drawing yet, else start a new one.
                    let h = l.hooks.iter().find(|(_, m)| !m.contains_key(&n)).map(|h| *h.0).unwrap_or(l.hooks.keys().next_back().map_or(1, |k| k + 1));
                    set_hook(st, h, Some(q));
                    st.view.act = Some(Action::Hook(h));
                }
            }
        }
        (Tool::Tracker, _) => track(st, q),
        _ => {}
    }
}

/// Whether the active layer can be drawn on; if not, the status bar says why.
fn open_layer(st: &mut Studio) -> bool {
    let why = match st.project.columns.get(st.col) {
        None => "Add a layer first",
        Some(c) if c.locked || !c.visible => "This layer is locked or hidden",
        _ if st.project.frozen(st.col) || !st.project.shown(st.col) => "The group of this layer is locked or hidden",
        _ => return true,
    };
    st.status = why.into();
    false
}

// ---------------------------------------------------------------- drawn again by Ctrl + R

fn from_corner(p: P, ox: f32, oy: f32) -> P { [p[0] - ox, p[1] - oy, p[2]] }
impl Trace {
    fn start(&mut self, b: &Brush, q: Pt, pressure: f32, lean: Option<[f32; 2]>) { *self = Trace { brush: Some(b.clone()), pts: vec![(q, pressure, 0.016, lean)], end: q, sweeps: vec![] } }
    fn add(&mut self, pts: &[(Pt, f32)], dt: f32, lean: Option<[f32; 2]>, end: Pt) {
        self.pts.extend(pts.iter().map(|(p, f)| (*p, *f, dt / pts.len() as f32, lean)));
        self.end = end;
    }
}
/// The stroke that just ended can be drawn again on another drawing, frame or layer of the same
/// type: same brush, same path, in the colour in hand then.
fn traced(st: &mut Studio, kind: LevelKind, lay: impl Fn(&mut Studio, &Trace) + 'static) {
    let t = std::mem::take(&mut st.view.trace);
    repeat::did(st, if st.tool == Tool::Eraser { "Eraser stroke" } else { "Stroke" }, move |st| {
        if !open_layer(st) { return }
        if st.active_kind() != Some(kind) { st.status = format!("This stroke was drawn on a {} layer", kind.name()); return }
        drop_float(st);
        lay(st, &t)
    })
}
fn lay_raster(st: &mut Studio, t: &Trace) {
    let (Some(brush), color) = (&t.brush, st.color) else { return };
    let Some(r) = target(st).and_then(|d| d.edit_raster()) else { return };
    let mut s = Stroke::new(brush, color, r.w, r.h, &r.px.full());
    let (ox, oy) = (r.w as f32 / 2.0, r.h as f32 / 2.0);
    for (p, pressure, dt, lean) in &t.pts { s.tilt(*lean); s.add(r.px.edit(), p.0 + ox, p.1 + oy, *pressure, *dt); }
    s.finish(r.px.edit(), t.end.0 + ox, t.end.1 + oy);
}
/// The palette operation of a stroke, with the style in hand now.
fn restyled(st: &Studio, op: Cmop) -> Cmop { let s = st.style as u32 + 1; Cmop { style: s, only: op.only.map(|o| if o == 0 { 0 } else { s }), ..op } }
fn lay_inked(st: &mut Studio, t: &Trace, op: Cmop) {
    let op = restyled(st, op);
    let Some(brush) = &t.brush else { return };
    let Some(c) = target(st).and_then(|d| d.edit_toonz()) else { return };
    let mut ink = CmStroke::new(brush, c, op);
    let (ox, oy) = (c.w as f32 / 2.0, c.h as f32 / 2.0);
    for (p, pressure, dt, lean) in &t.pts { ink.stroke.tilt(*lean); ink.add(c, p.0 + ox, p.1 + oy, *pressure, *dt); }
    ink.finish(c, t.end.0 + ox, t.end.1 + oy);
}
fn lay_sweeps(st: &mut Studio, t: &Trace, op: Cmop) {
    let op = restyled(st, op);
    let Some(c) = target(st).and_then(|d| d.edit_toonz()) else { return };
    let (ox, oy) = (-(c.w as f32) / 2.0, -(c.h as f32) / 2.0);
    for (a, b) in &t.sweeps { c.sweep(from_corner(*a, ox, oy), from_corner(*b, ox, oy), op.hard, &|p, a| op.apply(p, a)); }
}
fn fill_along(st: &mut Studio, at: &[Pt]) {
    let Some((q, rest)) = at.split_first() else { return };
    let fs = frames(st);
    for f in &fs { fill(st, *f, *q) }
    if rest.is_empty() { return }
    let walls: Vec<_> = fs.iter().map(|f| barrier(st, *f)).collect();
    for p in rest { for (f, w) in fs.iter().zip(&walls) { sweep_fill(st, *f, *p, w.as_ref()) } }
}
/// A shape of the geometric tool, with the brush in hand.
fn shape(st: &mut Studio, p: Vec<Pt>) {
    let (brush, size) = (shape_brush(st), st.opt.size);
    draw_path(st, &p, &brush, size);
    repeat::did(st, "Shape", move |st| if open_layer(st) { draw_path(st, &p, &brush, size) })
}
/// Selected strokes or pixels were moved, turned or scaled: again is as much once more, about the
/// same point of the selection.
fn transform_op(st: &mut Studio, grab: &Grab, sum: Mat) {
    let s = sum.0;
    if s.iter().zip(Mat::ID.0).all(|(a, b)| (a - b).abs() < 1e-4) { return }
    let turn = Mat([s[0], s[1], s[2], s[3], 0.0, 0.0]);
    let (name, corner) = match grab { Grab::Move => ("Move the selection", None), Grab::Rotate { .. } => ("Rotate the selection", None), Grab::Scale { corner, .. } => ("Scale the selection", *corner) };
    let (slide, spins) = (matches!(grab, Grab::Move), matches!(grab, Grab::Rotate { .. }));
    repeat::did(st, name, move |st| {
        let Some(b) = sel_box(st) else { st.status = "Select something in the drawing first".into(); return };
        let p = corner.map_or(anchor(st).unwrap_or(centroid(b)), |c| b[c]);
        transform(st, if slide { sum } else { about(p, turn) });
        if spins { turned(st, turn.0[1].atan2(turn.0[0]).to_degrees(), p) }
    })
}

fn c_level(st: &Studio) -> u32 { st.project.columns.get(st.col).map_or(0, |c| c.level) }
fn set_hook(st: &mut Studio, h: u32, p: Option<Pt>) {
    let Some(n) = st.project.columns.get(st.col).and_then(|c| c.cell(st.frame)) else { return };
    let lv = c_level(st);
    let Some(l) = st.project.levels.get_mut(&lv) else { return };
    match p {
        Some(p) => { l.hooks.entry(h).or_default().insert(n, [p.0, p.1]); }
        None => if let Some(m) = l.hooks.get_mut(&h) { m.remove(&n); if m.is_empty() { l.hooks.remove(&h); } },
    }
}
/// Frames an operation applies to: the sheet selection with "Frame range", else the current one.
/// Each drawing is listed once, whatever its exposure.
/// The Smooth of the Tool Properties (0 to 50) as an amount from 0 to 1: about a fifth at 2, two
/// thirds at 10, nearly all at 50.
pub fn smooth_amount(s: f32) -> f32 { (1.0 - 1.0 / (1.0 + s.max(0.0) * 0.15)).min(0.9) }
/// How much the tool in hand steadies the pen, from 0 to 1.
fn smoothing(st: &Studio, kind: LevelKind) -> f32 {
    match (kind, st.tool) {
        (LevelKind::Raster, _) => raster_brush(st).smoothing,
        (_, Tool::Eraser) => st.eraser.smoothing,
        _ => smooth_amount(st.opt.smooth),
    }
}
fn unit(x: f32, y: f32) -> Option<Pt> { let l = x.hypot(y); (l > 1e-4).then(|| (x / l, y / l)) }
/// A pen steadied by an amount: the line follows an average of where the pen has just been. It is
/// measured in time, so a tablet that reports often is steadied as much as a mouse. The line stays
/// within reach of the pen however quick it is, takes at each place the pressure the pen had
/// there, and at the end of the stroke comes to the pen in one curve.
#[derive(Clone, Debug, Default)]
pub struct Steady {
    amount: f32,
    /// Screen pixels per unit.
    zoom: f32,
    at: Pt,
    /// How far along the pen's way the line is, and that way: points, distances and pressures.
    done: f32,
    way: Vec<(Pt, f32, f32)>,
    /// Speed of the pen, in units per second.
    speed: f32,
    /// Where the line was heading, as a direction.
    heading: Pt,
}
impl Steady {
    /// The farthest the line trails behind the pen, in screen pixels, at full strength.
    const REACH: f32 = 80.0;
    pub fn new(amount: f32, q: Pt, pressure: f32, zoom: f32) -> Self {
        Steady { amount: amount.clamp(0.0, 0.95), zoom: zoom.max(1e-3), at: q, done: 0.0, way: vec![(q, 0.0, pressure)], speed: 0.0, heading: (0.0, 0.0) }
    }
    /// Where the pen was, and how hard it pressed, that far along its way.
    fn along(&self, d: f32) -> (Pt, f32) {
        let i = self.way.partition_point(|w| w.1 < d);
        let Some(b) = self.way.get(i).or(self.way.last()) else { return (self.at, 1.0) };
        let a = self.way[i.saturating_sub(1).min(self.way.len() - 1)];
        let t = if b.1 > a.1 { ((d - a.1) / (b.1 - a.1)).clamp(0.0, 1.0) } else { 1.0 };
        ((a.0.0 + (b.0.0 - a.0.0) * t, a.0.1 + (b.0.1 - a.0.1) * t), a.2 + (b.2 - a.2) * t)
    }
    /// The line for these samples of the pen, taken in `dt`, and the time it stands for. At the
    /// end, the way left to the pen is added.
    pub fn follow(&mut self, pts: &[(Pt, f32)], dt: f32, end: bool) -> (Vec<(Pt, f32)>, f32) {
        if self.amount <= 0.0 || self.way.is_empty() { return (pts.to_vec(), dt) }
        let step = (dt / pts.len().max(1) as f32).max(1e-4);
        // Time the line is behind at slow speeds.
        let slow = -1.0 / (60.0 * self.amount.ln());
        let mut out = Vec::with_capacity(pts.len());
        for (q, pressure) in pts {
            let (last, d, _) = *self.way.last().unwrap_or(&(*q, 0.0, 1.0));
            let moved = (q.0 - last.0).hypot(q.1 - last.1);
            self.way.push((*q, d + moved, *pressure));
            self.speed += (moved / step - self.speed) * (1.0 - (-step / 0.03).exp());
            let behind = slow / (1.0 + self.speed * self.zoom * slow / (Self::REACH * self.amount.powf(1.5)));
            // As if the pen had gone evenly from the last sample to this one, whatever their rate.
            let (k, b) = ((-step / behind.max(1e-4)).exp(), behind / step);
            let go = |at: f32, from: f32, to: f32| { let m = (to - from) * b; to - m + (at - from + m) * k };
            let was = self.at;
            self.at = (go(self.at.0, last.0, q.0), go(self.at.1, last.1, q.1));
            if let Some(h) = unit(self.at.0 - was.0, self.at.1 - was.1) { self.heading = h }
            self.done = go(self.done, d, d + moved);
            out.push((self.at, self.along(self.done).1));
        }
        // Only what is still ahead of the line is kept.
        let gone = self.way.partition_point(|w| w.1 < self.done).saturating_sub(1);
        self.way.drain(..gone);
        if !end { return (out, dt) }
        let rest = self.way.last().map_or(0.0, |w| w.1) - self.done;
        let gap = (self.speed * step).max(2.0 / self.zoom);
        let n = (rest / gap).ceil().clamp(1.0, 200.0) as usize;
        // One curve, from where the line is and the way it was going to where the pen stopped and
        // the way it came there. Where the pen turned back, it bends less, so it never loops.
        let end = self.way.last().map_or(self.at, |w| w.0);
        let (dx, dy) = (end.0 - self.at.0, end.1 - self.at.1);
        let (chord, len) = (unit(dx, dy).unwrap_or((0.0, 0.0)), dx.hypot(dy));
        let before = self.along(self.done + rest * 0.6).0;
        let bend = |t: Pt| { let k = len * (t.0 * chord.0 + t.1 * chord.1).max(0.1); (t.0 * k, t.1 * k) };
        let (a, b) = (bend(self.heading), bend(unit(end.0 - before.0, end.1 - before.1).unwrap_or(chord)));
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let (t2, t3) = (t * t, t * t * t);
            let (h1, h2, h3) = (t3 - 2.0 * t2 + t, 3.0 * t2 - 2.0 * t3, t3 - t2);
            let p = (self.at.0 + a.0 * h1 + dx * h2 + b.0 * h3, self.at.1 + a.1 * h1 + dy * h2 + b.1 * h3);
            out.push((if i == n { end } else { p }, self.along(self.done + rest * t).1));
        }
        (out, dt + step * n as f32)
    }
}
fn relax(k: f32, dist: f32, dt: f32) -> f32 {
    let fast = (dist / dt.max(0.001) / 1500.0).clamp(0.0, 1.0);
    k + (1.0 - k) * fast * (2.0 - fast)
}
fn frames(st: &Studio) -> Vec<usize> {
    let Some(s) = st.sheet.sel.filter(|s| st.opt.frame_range && s.cols().contains(&st.col)) else { return vec![st.frame] };
    let Some(c) = st.project.columns.get(st.col) else { return vec![] };
    let mut seen = vec![];
    (s.a..=s.b).filter(|f| c.cell(*f).is_some_and(|n| if seen.contains(&n) { false } else { seen.push(n); true })).collect()
}

fn raster_brush(st: &Studio) -> Brush {
    let mut b = st.active_brush();
    match st.tool {
        Tool::PaintBrush => b = Brush { size: st.opt.size, hardness: st.opt.hardness, blend: Blend::Behind, smoothing: 0.2, ..Default::default() },
        Tool::Finger => b = Brush { size: st.opt.finger, hardness: 0.4, wet: 1.0, dilution: 1.0, flow: 0.7, spacing: 0.06, smoothing: 0.1, ..Default::default() },
        Tool::Brush => {
            if st.opt.behind && b.blend != Blend::Erase { b.blend = Blend::Behind }
            b.lock_alpha = st.opt.lock_alpha;
        }
        _ => {}
    }
    // Stamps that keep their angle on screen turn against the view.
    b.screen_rot = -st.view.rot.to_radians() * if st.view.flip { -1.0 } else { 1.0 };
    b
}

fn transform(st: &mut Studio, m: Mat) {
    // The anchor point goes along.
    let p = pose_mut(st);
    for a in [&mut p.anchor, &mut p.hub] { *a = a.map(|a| m.apply(a.0, a.1)) }
    if let Some((col, _, f)) = &mut st.view.float {
        let Some(d) = st.project.drawing(*col, st.frame) else { return };
        let (w, h) = size_of(d, &st.project);
        // The float lives in pixel space, the gesture in stage space.
        f.m = Mat::translate(w / 2.0, h / 2.0).mul(m).mul(Mat::translate(-w / 2.0, -h / 2.0)).mul(f.m);
        return;
    }
    let sel = st.view.selected.clone();
    let w = if st.opt.keep_width { 1.0 } else { m.factor() };
    if let (false, Some(v)) = (sel.is_empty(), vector(st)) { for i in sel { if let Some(s) = v.strokes.get_mut(i) { s.map(m, w) } } }
}

fn click_select(ui: &Ui, st: &mut Studio, q: Pt, local: Mat) {
    if st.tool != Tool::Select { return }
    let Some(v) = peek(st) else { return };
    let tol = 5.0 / local.factor().max(0.01);
    let hit = v.strokes.iter().rposition(|s| vt::hits(s, q.0, q.1, tol));
    let group = hit.map_or(0, |i| v.strokes[i].group);
    let mut new: Vec<usize> = hit.into_iter().collect();
    if group > 0 { new = (0..v.strokes.len()).filter(|i| v.strokes[*i].group == group).collect() }
    if ui.input(|i| i.modifiers.shift) {
        for i in new { if st.view.selected.contains(&i) { st.view.selected.retain(|s| *s != i) } else { st.view.selected.push(i) } }
    } else { st.view.selected = new }
}

fn close_poly(ui: &Ui, st: &mut Studio) {
    let p = std::mem::take(&mut st.view.poly);
    if st.tool == Tool::Geometric { if p.len() > 1 { shape(st, p) } }
    else if p.len() > 2 { apply_region(ui, st, p) }
}

/// A finished rectangle, lasso or polyline, in drawing space.
pub fn apply_region(ui: &Ui, st: &mut Studio, poly: Vec<Pt>) {
    let kind = st.active_kind();
    let pts: Vec<P> = poly.iter().map(|p| [p.0, p.1, 0.0]).collect();
    if st.tool == Tool::Select {
        let touching = st.opt.include_touching;
        if let Some(v) = peek(st) {
            let sel = (0..v.strokes.len()).filter(|i| {
                let s = vt::densify(&v.strokes[*i].pts, 4.0);
                if touching { s.iter().any(|p| vt::inside(&pts, p[0], p[1])) } else { s.iter().all(|p| vt::inside(&pts, p[0], p[1])) }
            }).collect::<Vec<_>>();
            if ui.input(|i| i.modifiers.shift) { for i in sel { if !st.view.selected.contains(&i) { st.view.selected.push(i) } } } else { st.view.selected = sel }
            return;
        }
        let Some(d) = st.project.drawing_mut(st.col, st.frame) else { return };
        let f = match d {
            Drawing::Raster(_) => d.edit_raster().and_then(|r| { let m = mask(&poly, r.w, r.h); Float::lift_raster(r, &m, true) }),
            Drawing::Toonz(_) => d.edit_toonz().and_then(|c| { let m = mask(&poly, c.w, c.h); Float::lift_cm(c, &m, true) }),
            Drawing::Vector(_) => None,
        };
        if let Some(f) = f { set_float(ui.ctx(), st, f) }
        return;
    }
    let o = &st.opt;
    let (invert, style, color, sel_e, sel_f) = (o.invert, st.style, st.color, o.erase_selective, o.fill_selective);
    let (et, ft, gap, dist, angle, tol) = (o.erase_target, o.fill_target, o.gap, o.tape_dist, o.tape_angle, o.tolerance);
    let tool = st.tool;
    for f in frames(st) {
        let Some(d) = st.project.drawing_mut(st.col, f) else { continue };
        match (tool, kind) {
            (Tool::Eraser, Some(LevelKind::Vector)) => if let Some(v) = d.edit_vector() {
                vt::erase(v, 2.0, |p| vt::inside(&pts, p[0], p[1]) != invert, sel_e.then_some(style));
            },
            (Tool::Eraser, Some(LevelKind::Raster)) => if let Some(r) = d.edit_raster() {
                let m = mask(&poly, r.w, r.h);
                let px = r.px.edit();
                for (i, m) in m.into_iter().enumerate() { if m != invert { px[i * 4..i * 4 + 4].fill(0) } }
            },
            (Tool::Eraser, Some(LevelKind::Toonz)) => if let Some(c) = d.edit_toonz() {
                let only = sel_e.then_some(style as u32 + 1);
                for (i, m) in mask(&poly, c.w, c.h).into_iter().enumerate() { if m != invert { c.px[i] = Cm::erase_px(c.px[i], 255, et, only) } }
            },
            (Tool::Fill, Some(LevelKind::Toonz)) => if let Some(c) = d.edit_toonz() {
                let m = mask(&poly, c.w, c.h);
                if ft != Target::Areas { for i in 0..m.len() { let (k, p, t) = rt::unpack(c.px[i]); if m[i] && k != 0 { c.px[i] = rt::pack(style as u32 + 1, p, t) } } }
                if ft != Target::Lines { let r = enclosed(&m, c.px.full().iter().map(|p| rt::unpack(*p).2 >= 128), c.w as usize, c.h as usize); c.paint_mask(&r, style as u32 + 1, sel_f.then_some(0)) }
            },
            (Tool::Fill, Some(LevelKind::Raster)) => if let Some(r) = d.edit_raster() {
                let m = mask(&poly, r.w, r.h);
                let e = enclosed(&m, r.px.full().chunks(4).map(|p| p[3] <= tol), r.w as usize, r.h as usize);
                rt::paint_mask(r, &e, color, true);
            },
            (Tool::Fill, Some(LevelKind::Vector)) => {
                let (w, h) = (st.project.width, st.project.height);
                let free = vector_free(&st.project, st.col, f);
                let (wu, hu) = (w as usize, h as usize);
                let mut e = enclosed(&mask(&poly, w, h), free.iter().copied(), wu, hu);
                if gap > 0 { e.iter_mut().zip(&free).for_each(|(a, b)| *a &= *b) }
                // One fill per connected area, so each can be recoloured on its own.
                while let Some(i) = e.iter().position(|x| *x) {
                    let one = rt::region(&e, wu, hu, i % wu, i / wu, 0);
                    e.iter_mut().zip(&one).for_each(|(a, b)| *a &= !*b);
                    add_vector_fill(&mut st.project, st.col, f, one, style);
                }
            }
            (Tool::Tape, Some(LevelKind::Vector)) => if let Some(v) = d.edit_vector() {
                let n = vt::auto_close(v, dist, |x, y| vt::inside(&pts, x, y));
                st.status = format!("{n} gap(s) closed");
            },
            (Tool::Tape, Some(LevelKind::Toonz)) => if let Some(c) = d.edit_toonz() {
                let m = mask(&poly, c.w, c.h);
                let ink: Vec<bool> = c.px.full().iter().map(|p| { let (i, _, t) = rt::unpack(*p); i != 0 && t < 128 }).collect();
                let g = rt::gaps(&ink, c.w as usize, c.h as usize, dist, angle);
                let w = c.w as usize;
                let mut n = 0;
                for (a, b) in g.into_iter().filter(|(a, _)| m[a.1 as usize * w + a.0 as usize]) {
                    n += 1;
                    c.sweep([a.0 + 0.5, a.1 + 0.5, 2.0], [b.0 + 0.5, b.1 + 0.5, 2.0], 1.0, &|p, k| Cm::ink_px(p, k, style as u32 + 1, false, false));
                }
                st.status = format!("{n} gap(s) closed");
            },
            (Tool::Tape, Some(LevelKind::Raster)) => if let Some(r) = d.edit_raster() {
                let m = mask(&poly, r.w, r.h);
                let ink: Vec<bool> = r.px.full().chunks(4).map(|p| p[3] > 127).collect();
                let w = r.w as usize;
                let g: Vec<_> = rt::gaps(&ink, w, r.h as usize, dist, angle).into_iter().filter(|(a, _)| m[a.1 as usize * w + a.0 as usize]).collect();
                let b = Brush { size: 2.5, smoothing: 0.0, ..Default::default() };
                for (a, e) in &g {
                    let mut s = Stroke::new(&b, color, r.w, r.h, &r.px.full());
                    s.add(r.px.edit(), a.0 + 0.5, a.1 + 0.5, 1.0, 0.016);
                    s.finish(r.px.edit(), e.0 + 0.5, e.1 + 0.5);
                }
                st.status = format!("{} gap(s) closed", g.len());
            },
            _ => {}
        }
    }
}
fn mask(poly: &[Pt], w: u32, h: u32) -> Vec<bool> {
    rt::polygon(&poly.iter().map(|p| (p.0 + w as f32 / 2.0, p.1 + h as f32 / 2.0)).collect::<Vec<_>>(), w, h)
}
/// Free pixels of a lasso that cannot reach its border: the areas enclosed by lines inside it.
fn enclosed(m: &[bool], free: impl Iterator<Item = bool>, w: usize, h: usize) -> Vec<bool> {
    let ok: Vec<bool> = m.iter().zip(free).map(|(a, b)| *a && b).collect();
    let mut open = vec![false; ok.len()];
    let mut todo: Vec<usize> = (0..ok.len()).filter(|i| {
        let (x, y) = (i % w, i / w);
        ok[*i] && (x == 0 || y == 0 || x + 1 == w || y + 1 == h || !m[i - 1] || !m[i + 1] || !m[i - w] || !m[i + w])
    }).collect();
    for i in &todo { open[*i] = true }
    while let Some(i) = todo.pop() {
        let (x, y) = (i % w, i / w);
        let mut go = |j: usize| if ok[j] && !open[j] { open[j] = true; todo.push(j) };
        if x > 0 { go(i - 1) }
        if x + 1 < w { go(i + 1) }
        if y > 0 { go(i - w) }
        if y + 1 < h { go(i + w) }
    }
    ok.iter().zip(open).map(|(a, b)| *a && !b).collect()
}

/// Pixels of a vector drawing not covered by its lines.
fn vector_free(p: &Project, col: usize, f: usize) -> Vec<bool> {
    let Some(Drawing::Vector(v)) = p.drawing(col, f) else { return vec![] };
    let lines = Vector::of(v.strokes.iter().filter(|s| !s.fill).cloned().collect());
    let mut pm = crate::node_fx::blank(p.width, p.height);
    let opaque: Vec<[u8; 4]> = p.column_palette(col).iter().map(|_| [0, 0, 0, 255]).collect();
    crate::render::draw_vector(&mut pm, &lines, &opaque, Mat::translate(p.width as f32 / 2.0, p.height as f32 / 2.0));
    pm.pixels().iter().map(|p| p.alpha() < 128).collect()
}
fn add_vector_fill(p: &mut Project, col: usize, f: usize, mut m: Vec<bool>, style: usize) {
    let (w, h) = (p.width as usize, p.height as usize);
    // Run under the lines by a pixel so no gap shows at their antialiased edge.
    let src = m.clone();
    for i in 0..src.len() {
        let (x, y) = (i % w, i / w);
        m[i] = src[i] || (x > 0 && src[i - 1]) || (x + 1 < w && src[i + 1]) || (y > 0 && src[i - w]) || (y + 1 < h && src[i + w]);
    }
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let Some(s) = vt::mask_to_fill(&m, w, h, style, |x, y| (x - cx, y - cy)) else { return };
    if let Some(v) = p.drawing_mut(col, f).and_then(|d| d.edit_vector()) { v.strokes.insert(0, s) }
}

/// Sample All Layers: the lines of the other visible layers at frame `f`, in the pixels of a
/// `w` × `h` drawing of the active layer (drawings share their centre).
fn barrier(st: &Studio, f: usize) -> Option<(u32, u32, Vec<bool>)> {
    if !st.opt.fill_all { return None }
    let p = &st.project;
    let (w, h) = match p.drawing(st.col, f) { Some(Drawing::Raster(r)) => (r.w, r.h), Some(Drawing::Toonz(c)) => (c.w, c.h), _ => (p.width, p.height) };
    let mut m = vec![false; (w * h) as usize];
    for c in (0..p.columns.len()).filter(|c| *c != st.col && p.shown(*c)) {
        let (ow, oh, line): (u32, u32, Box<dyn Fn(usize) -> bool>) = match p.drawing(c, f) {
            // Any ink of another layer is a line to fill up to, however faint.
            Some(Drawing::Raster(r)) => (r.w, r.h, Box::new(move |i| r.px[i * 4 + 3] > rt::INK)),
            Some(Drawing::Toonz(t)) => (t.w, t.h, Box::new(move |i| { let (k, _, tone) = rt::unpack(t.px[i]); k != 0 && 255 - tone > rt::INK as u32 })),
            Some(Drawing::Vector(_)) => { let free = vector_free(p, c, f); (p.width, p.height, Box::new(move |i| !free[i])) }
            None => continue,
        };
        let (dx, dy) = ((ow as i32 - w as i32) / 2, (oh as i32 - h as i32) / 2);
        for y in 0..h as i32 {
            let oy = y + dy;
            if oy < 0 || oy >= oh as i32 { continue }
            for x in 0..w as i32 {
                let ox = x + dx;
                if ox >= 0 && ox < ow as i32 && line((oy as u32 * ow + ox as u32) as usize) { m[(y as u32 * w + x as u32) as usize] = true }
            }
        }
    }
    Some((w, h, m))
}
fn fill(st: &mut Studio, f: usize, q: Pt) {
    let wall = barrier(st, f);
    let o = &st.opt;
    let (style, color, gap, t, tol, only) = (st.style, st.color, o.gap, o.fill_target, o.tolerance, o.fill_selective);
    let (col, hold) = (st.col, st.create_in_hold);
    let Some(d) = st.project.ensure_drawing(col, f, hold) else { return };
    match d {
        Drawing::Raster(_) => if let Some(r) = d.edit_raster() {
            let (x, y) = ((q.0 + r.w as f32 / 2.0).floor() as i32, (q.1 + r.h as f32 / 2.0).floor() as i32);
            let inside = x >= 0 && y >= 0 && x < r.w as i32 && y < r.h as i32;
            let a = if inside { r.px[((y as u32 * r.w + x as u32) * 4 + 3) as usize] } else { 0 };
            // A click on a line, or on its soft edge or grain, would fill that ink alone, leaving
            // a jagged halo: such pixels are never a seed. Solid colour can be refilled.
            if a > rt::INK && a < 250 { return }
            let wall = wall.as_ref().filter(|b| (b.0, b.1) == (r.w, r.h)).map(|b| &b.2[..]);
            if !only || a <= tol { rt::flood_over(r, x, y, color, tol, gap, wall) }
        },
        Drawing::Toonz(_) => if let Some(c) = d.edit_toonz() {
            let (x, y) = ((q.0 + c.w as f32 / 2.0).floor() as i32, (q.1 + c.h as f32 / 2.0).floor() as i32);
            let wall = wall.as_ref().filter(|b| (b.0, b.1) == (c.w, c.h)).map(|b| &b.2[..]);
            if !only || c.at(x, y).is_some_and(|p| rt::unpack(p).1 == 0) { c.fill_over(x, y, style as u32 + 1, gap, t, wall); }
        },
        Drawing::Vector(_) => {
            if let Some(v) = d.edit_vector() {
                if t != Target::Areas { if let Some(s) = v.strokes.iter_mut().rev().find(|s| !s.fill && vt::hits(s, q.0, q.1, 1.0)) { s.style = style; return } }
                if t == Target::Lines { return }
                if let Some(s) = v.strokes.iter_mut().rev().find(|s| s.fill && vt::hits(s, q.0, q.1, 0.0)) { if !only { s.style = style } return }
            }
            let (w, h) = (st.project.width as usize, st.project.height as usize);
            let (x, y) = ((q.0 + w as f32 / 2.0).floor(), (q.1 + h as f32 / 2.0).floor());
            if x < 0.0 || y < 0.0 || x >= w as f32 || y >= h as f32 { return }
            let m = rt::region(&vector_free(&st.project, col, f), w, h, x as usize, y as usize, gap);
            if m.iter().enumerate().any(|(i, b)| *b && (i % w == 0 || i % w == w - 1 || i < w || i >= w * (h - 1))) {
                st.status = "This area is open: raise Close gaps or use the Tape tool".into();
                return;
            }
            add_vector_fill(&mut st.project, col, f, m, style);
        }
    }
}

/// One sample of a drag fill. It fills only from a pixel that is open, still unfilled and clear
/// of every line and its antialiased edge, so sweeping across line art never paints the lines.
fn sweep_fill(st: &mut Studio, f: usize, q: Pt, wall: Option<&(u32, u32, Vec<bool>)>) {
    let (style, color, gap, tol) = (st.style as u32 + 1, st.color, st.opt.gap, st.opt.tolerance);
    let blocked = |w: u32, h: u32, i: usize| wall.is_some_and(|b| (b.0, b.1) == (w, h) && b.2[i]);
    let Some(d) = st.project.drawing_mut(st.col, f) else { return };
    match d {
        Drawing::Raster(_) => if let Some(r) = d.edit_raster() {
            let (x, y) = ((q.0 + r.w as f32 / 2.0).floor() as i32, (q.1 + r.h as f32 / 2.0).floor() as i32);
            let (w, h) = (r.w, r.h);
            if !sweep_open(x, y, w, h, |i| r.px[i * 4 + 3] <= rt::INK && !blocked(w, h, i)) { return }
            rt::flood_over(r, x, y, color, tol, gap, wall.filter(|b| (b.0, b.1) == (w, h)).map(|b| &b.2[..]));
        },
        Drawing::Toonz(_) => if let Some(c) = d.edit_toonz() {
            let (x, y) = ((q.0 + c.w as f32 / 2.0).floor() as i32, (q.1 + c.h as f32 / 2.0).floor() as i32);
            let (w, h) = (c.w, c.h);
            if !sweep_open(x, y, w, h, |i| rt::unpack(c.px[i]).2 == 255 && !blocked(w, h, i)) { return }
            if c.at(x, y).is_some_and(|p| rt::unpack(p).1 == style) { return }
            c.fill_over(x, y, style, gap, Target::Areas, wall.filter(|b| (b.0, b.1) == (w, h)).map(|b| &b.2[..]));
        },
        Drawing::Vector(_) => {}
    }
}
/// Whether a drag-fill sample at (x, y) is on open paper: it and the pixels two around it.
fn sweep_open(x: i32, y: i32, w: u32, h: u32, free: impl Fn(usize) -> bool) -> bool {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 { return false }
    (-2..=2).all(|dy| (-2..=2).all(|dx| {
        let (a, b) = (x + dx, y + dy);
        a < 0 || b < 0 || a >= w as i32 || b >= h as i32 || free((b as u32 * w + a as u32) as usize)
    }))
}

/// Erase vector lines around each point; with pressure on, a light touch erases a narrower path.
fn erase_vector(st: &mut Studio, at: &[(Pt, f32)]) {
    let at: Vec<(Pt, f32)> = at.iter().map(|(q, p)| (*q, width(&st.opt, *p).max(0.5) / 2.0)).collect();
    let r = at.iter().map(|a| a.1).fold(0.0, f32::max);
    let only = st.opt.erase_selective.then_some(st.style);
    let near = |s: &VStroke| at.iter().any(|(q, r)| if s.fill { vt::hits(s, q.0, q.1, 0.0) } else { vt::hits(s, q.0, q.1, *r) });
    if !peek(st).is_some_and(|v| v.strokes.iter().any(near)) { return }
    if let Some(v) = vector(st) {
        v.strokes.retain(|s| !(s.fill && near(s) && only.is_none_or(|o| o == s.style)));
        vt::erase(v, r / 2.0, |p| at.iter().any(|(q, r)| (q.0 - p[0]).hypot(q.1 - p[1]) <= *r), only);
    }
}

fn finish_vector(st: &mut Studio, p: Vec<P>) {
    let o = &st.opt;
    // Accuracy 100 keeps everything, 1 tolerates two pixels.
    let p = vt::simplify(&p, (100.0 - o.accuracy) / 50.0 + 0.05);
    // Through the kept points as a curve: fast strokes never turn into straight pieces.
    let mut p = vt::smooth_path(&p, 3.0);
    let n = p.len() - 1;
    if o.auto_close && n > 2 && vt::dist(p[0], p[n]) < o.size * 2.0 + 10.0 { p.push(p[0]) }
    add_stroke(st, p.clone());
    repeat::did(st, "Stroke", move |st| {
        if !open_layer(st) { return }
        if st.active_kind() != Some(LevelKind::Vector) { st.status = "This stroke was drawn on a Vector layer".into(); return }
        add_stroke(st, p.clone())
    })
}
fn add_stroke(st: &mut Studio, p: Vec<P>) {
    let (style, under, af, ag) = (st.style, st.opt.under, st.opt.auto_fill, st.opt.auto_group);
    let Some(v) = target(st).and_then(|d| d.edit_vector()) else { return };
    let closed = p.len() > 3 && vt::dist(p[0], p[p.len() - 1]) < 0.5;
    let group = if ag && closed { v.strokes.iter().map(|s| s.group).max().unwrap_or(0) + 1 } else { 0 };
    let mut add = vec![];
    if af && closed { add.push(VStroke { fill: true, group, ..VStroke::line(p.clone(), style) }) }
    add.push(VStroke { group, ..VStroke::line(p, style) });
    if under { v.strokes.splice(0..0, add); } else { v.strokes.extend(add) }
}
/// The brush as shapes are drawn with it: exactly where they are, whole to their ends.
fn shape_brush(st: &Studio) -> Brush { Brush { smoothing: 0.0, stabilize: 0.0, motion_filter: 0.0, taper: 0.0, taper_end: 0.0, ..raster_brush(st) } }
/// Points close enough for a brush to follow each side and turn at each corner.
fn along(pts: &[Pt], mut f: impl FnMut(f32, f32)) {
    for w in pts.windows(2) {
        let n = ((w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) / 4.0).ceil().max(1.0) as i32;
        for i in 0..=n { let t = i as f32 / n as f32; f(w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t) }
    }
}
/// Draw a polyline with the current brush or pen (geometric tool).
fn draw_path(st: &mut Studio, pts: &[Pt], brush: &Brush, size: f32) {
    match st.active_kind() {
        Some(LevelKind::Vector) => add_stroke(st, pts.iter().map(|p| [p.0, p.1, size]).collect()),
        Some(LevelKind::Toonz) => {
            // The preset, as the Brush tool lays it: in the current style of the palette.
            let brush = CmStroke::brush(brush.clone());
            let op = Cmop { erase: false, paint: false, target: Target::Lines, style: st.style as u32 + 1, only: None, hard: st.opt.hardness, lock: st.opt.lock_alpha, under: st.opt.under };
            let Some(c) = target(st).and_then(|d| d.edit_toonz()) else { return };
            let mut ink = CmStroke::new(&brush, c, op);
            let (ox, oy) = (c.w as f32 / 2.0, c.h as f32 / 2.0);
            along(pts, |x, y| { ink.add(c, x + ox, y + oy, 1.0, 0.05); });
            let e = pts[pts.len() - 1];
            ink.finish(c, e.0 + ox, e.1 + oy);
        }
        Some(LevelKind::Raster) => {
            let color = st.color;
            let Some(r) = target(st).and_then(|d| d.edit_raster()) else { return };
            let mut s = Stroke::new(brush, color, r.w, r.h, &r.px.full());
            let (ox, oy) = (r.w as f32 / 2.0, r.h as f32 / 2.0);
            along(pts, |x, y| { s.add(r.px.edit(), x + ox, y + oy, 1.0, 0.05); });
            let e = pts[pts.len() - 1];
            s.finish(r.px.edit(), e.0 + ox, e.1 + oy);
        }
        None => {}
    }
}

fn type_text(ui: &Ui, st: &mut Studio) {
    if ui.ctx().wants_keyboard_input() { return }
    let ev = ui.input(|i| i.events.clone());
    let Studio { view, opt, .. } = &mut *st;
    if view.text.as_mut().is_some_and(|t| t.events(&opt.look, &ev)) { finish_text(st) }
}
pub fn finish_text(st: &mut Studio) {
    let Some(t) = st.view.text.take() else { return };
    if t.text.trim().is_empty() { return }
    let same = t.clone();
    repeat::did(st, "Text", move |st| if open_layer(st) { st.view.text = Some(same.clone()); finish_text(st) });
    let strokes = crate::text_tool::strokes(&t.text, &st.opt.look, t.at.0, t.at.1, st.style);
    let (color, style) = (st.color, st.style as u32 + 1);
    match target(st) {
        Some(d @ Drawing::Vector(_)) => if let Some(v) = d.edit_vector() {
            let g = v.strokes.iter().map(|s| s.group).max().unwrap_or(0) + 1;
            v.strokes.extend(strokes.into_iter().map(|s| VStroke { group: g, ..s }));
        },
        Some(d @ Drawing::Raster(_)) => if let Some(r) = d.edit_raster() {
            let mut pm = crate::node_fx::blank(r.w, r.h);
            let v = Vector::of(strokes.into_iter().map(|s| VStroke { style: 0, ..s }).collect());
            crate::render::draw_vector(&mut pm, &v, &[color], Mat::translate(r.w as f32 / 2.0, r.h as f32 / 2.0));
            if let Some(mut d) = tiny_skia::PixmapMut::from_bytes(r.px.edit(), r.w, r.h) { d.draw_pixmap(0, 0, pm.as_ref(), &Default::default(), tiny_skia::Transform::identity(), None) }
        },
        Some(d @ Drawing::Toonz(_)) => if let Some(c) = d.edit_toonz() {
            let mut pm = crate::node_fx::blank(c.w, c.h);
            let v = Vector::of(strokes.into_iter().map(|s| VStroke { style: 0, ..s }).collect());
            crate::render::draw_vector(&mut pm, &v, &[[0, 0, 0, 255]], Mat::translate(c.w as f32 / 2.0, c.h as f32 / 2.0));
            for (p, a) in c.px.edit().iter_mut().zip(pm.pixels()) { if a.alpha() > 0 { *p = Cm::ink_px(*p, a.alpha() as u32, style, false, false) } }
        },
        None => {}
    }
}

fn control_point(st: &mut Studio, q: Pt, local: Mat, start: Pos2, ctrl: bool, tol: f32) {
    if let (Some((k, sel)), Some(v)) = (st.view.cp, peek(st)) {
        if let Some(s) = v.strokes.get(k).cloned() {
            if let Some(n) = sel.filter(|n| *n < s.nodes.len()) {
                let d = &s.nodes[n];
                for (part, h) in [(1, d.l), (2, d.r)] {
                    if h != [0.0; 2] && pp(local, (d.p[0] + h[0], d.p[1] + h[1])).distance(start) < 8.0 {
                        st.view.act = Some(Action::Cp { stroke: k, node: n, part });
                        return;
                    }
                }
            }
            if let Some(n) = s.nodes.iter().position(|n| pp(local, (n.p[0], n.p[1])).distance(start) < 8.0) {
                st.view.cp = Some((k, Some(n)));
                // Ctrl pulls a fresh symmetric pair of handles out of a corner.
                let part = if ctrl && s.nodes[n].r == [0.0; 2] { 2 } else { 0 };
                if part == 2 { if let Some(s) = vector(st).and_then(|v| v.strokes.get_mut(k)) { s.nodes[n].smooth = true; s.nodes[n].l = [-1.0, 0.0] } }
                st.view.act = Some(Action::Cp { stroke: k, node: n, part });
                return;
            }
        }
    }
    let Some(h) = peek(st).and_then(|v| vt::nearest(v, q.0, q.1)).filter(|h| h.d < tol * 2.0) else { st.view.cp = None; return };
    let same = st.view.cp.is_some_and(|c| c.0 == h.stroke);
    let Some(s) = vector(st).map(|v| &mut v.strokes[h.stroke]) else { return };
    if s.nodes.is_empty() {
        s.nodes = vt::to_nodes(&s.pts, 2.0);
        s.pts = vt::from_nodes(&s.nodes);
    }
    let n = if ctrl && same { vt::insert_node(s, q.0, q.1) } else { None };
    st.view.cp = Some((h.stroke, n));
}

fn skeleton(st: &mut Studio, w: Pt, screen: Mat, ctrl: bool, shift: bool, f: f32) {
    let Some((id, d)) = rig::pick(&st.project, w.0, w.1, f) else { return };
    let near = d * screen.factor() < 14.0;
    match st.opt.skel {
        SkelMode::Build if near => {
            st.obj = id;
            if let Some(c) = st.project.column_of(id) { st.select_column(c) }
            st.view.act = Some(if ctrl { Action::Link(id) } else { Action::Joint(id) });
        }
        SkelMode::Build => {}
        SkelMode::Ik if ctrl => if near { if let Some(o) = st.project.object_mut(id) { o.pinned = !o.pinned } },
        mode => {
            // Grab the layer whose artwork is under the cursor, else the nearest joint.
            let hit = (0..st.project.columns.len()).rev().find(|c| opaque(&st.project, *c, st.frame, w)).map(|c| st.project.columns[c].obj);
            let id = if near { id } else { hit.unwrap_or(id) };
            st.obj = id;
            if let Some(c) = st.project.column_of(id) { st.select_column(c) }
            if st.opt.global_key && st.prefs.auto_key { key_all(st) }
            let grabbed = st.project.world(id, f).inverse().apply(w.0, w.1);
            st.view.act = Some(if mode == SkelMode::Ik { Action::Ik { id, grabbed } } else { Action::Bone { id, last: w, slide: shift } });
        }
    }
}
/// Key what was moved on the canvas without a key. When nothing was: where the object is, how big
/// and how turned.
fn key_moved(st: &mut Studio) {
    let f = st.frame as f32;
    let mut any = false;
    for c in st.project.objects.iter_mut().flat_map(|o| &mut o.channels).filter(|c| c.style.is_none() && c.held.is_some()) { c.key_here(f); any = true }
    if any { return }
    let id = st.obj;
    if let Some(o) = st.project.object_mut(id) { for c in [POS_X, POS_Y, ROT, SCALE_X, SCALE_Y] { o.channels[c].key_here(f) } }
}
pub fn key_all(st: &mut Studio) {
    let f = st.frame as f32;
    let id = st.obj;
    if let Some(o) = st.project.object_mut(id) { for c in o.channels.iter_mut().filter(|c| !c.locked && c.style.is_none()) { let v = c.base(f); c.set_key(f, v); } }
}
/// Does a layer have something at this stage position?
pub fn opaque(p: &Project, col: usize, frame: usize, w: Pt) -> bool {
    if !p.shown(col) { return false }
    let (x, y) = p.world(p.columns[col].obj, frame as f32).inverse().apply(w.0, w.1);
    match p.drawing(col, frame) {
        Some(Drawing::Vector(v)) => v.strokes.iter().any(|s| vt::hits(s, x, y, 2.0)),
        Some(Drawing::Raster(r)) => {
            let (a, b) = ((x + r.w as f32 / 2.0) as i32, (y + r.h as f32 / 2.0) as i32);
            a >= 0 && b >= 0 && a < r.w as i32 && b < r.h as i32 && r.px[((b as u32 * r.w + a as u32) * 4 + 3) as usize] > 20
        }
        Some(Drawing::Toonz(c)) => c.at((x + c.w as f32 / 2.0) as i32, (y + c.h as f32 / 2.0) as i32).is_some_and(|q| q != rt::EMPTY),
        None => false,
    }
}
fn auto_select(st: &mut Studio, screen: Mat, at: Pos2) {
    let w = screen.inverse().apply(at.x, at.y);
    if let Some(c) = (0..st.project.columns.len()).rev().find(|c| opaque(&st.project, *c, st.frame, w)) { st.select_column(c) }
}

fn pick_style(st: &mut Studio, q: Pt) {
    let t = st.opt.paint_target;
    let found = match st.project.drawing(st.col, st.frame) {
        Some(Drawing::Raster(r)) => {
            let (px, py) = ((q.0 + r.w as f32 / 2.0) as i32, (q.1 + r.h as f32 / 2.0) as i32);
            if px < 0 || py < 0 || px >= r.w as i32 || py >= r.h as i32 { return }
            let p = r.at(px as u32, py as u32);
            if p[3] == 0 { return }
            let un = |c: u8| (c as u32 * 255 / p[3] as u32).min(255) as u8;
            st.color = [un(p[0]), un(p[1]), un(p[2]), 255];
            None
        }
        Some(Drawing::Vector(v)) => v.strokes.iter().rev().find(|s| (t == Target::Both || s.fill == (t == Target::Areas)) && vt::hits(s, q.0, q.1, 3.0))
            .or_else(|| v.strokes.iter().rev().find(|s| vt::hits(s, q.0, q.1, 3.0))).map(|s| s.style),
        Some(Drawing::Toonz(c)) => c.at((q.0 + c.w as f32 / 2.0) as i32, (q.1 + c.h as f32 / 2.0) as i32).and_then(|p| {
            let (i, p, tone) = rt::unpack(p);
            let s = if tone < 128 && t != Target::Areas { i } else if t == Target::Lines { i } else { p };
            (s as usize).checked_sub(1)
        }),
        None => None,
    };
    if let Some(s) = found { st.pick_style(s) }
}
fn pick_rgb(st: &mut Studio, w: Pt) {
    let cam = st.project.world(st.project.camera, st.frame as f32).inverse();
    let (x, y) = cam.apply(w.0, w.1);
    let pm = crate::render::render_frame(&st.project, st.frame, 0.5, true);
    let (x, y) = ((x / 2.0 + pm.width() as f32 / 2.0), (y / 2.0 + pm.height() as f32 / 2.0));
    if x < 0.0 || y < 0.0 { return }
    if let Some(p) = pm.pixel(x as u32, y as u32).filter(|p| p.alpha() > 0).map(|p| p.demultiply()) { st.set_color([p.red(), p.green(), p.blue(), 255]) }
}

/// Track the feature under the cursor over the following drawings, writing a hook on each.
fn track(st: &mut Studio, q: Pt) {
    let size = st.opt.track as i32;
    let bytes = |p: &Project, col: usize, f: usize| -> Option<(Vec<u8>, u32, u32)> {
        match p.drawing(col, f)? {
            Drawing::Raster(r) => Some((r.px.full().into_owned(), r.w, r.h)),
            Drawing::Toonz(c) => Some((c.bytes(&p.column_colors(col, f)), c.w, c.h)),
            Drawing::Vector(_) => None,
        }
    };
    let Some((mut a, w, h)) = bytes(&st.project, st.col, st.frame) else { return };
    let (ox, oy) = (w as f32 / 2.0, h as f32 / 2.0);
    let end = match st.sheet.sel.filter(|s| st.opt.frame_range && s.cols().contains(&st.col)) { Some(s) => s.b, None => st.project.columns[st.col].len().saturating_sub(1) };
    let lv = c_level(st);
    let hook = st.project.levels.get(&lv).and_then(|l| l.hooks.keys().next_back().copied()).unwrap_or(0) + 1;
    let (mut x, mut y) = (q.0 + ox, q.1 + oy);
    let (home, mut n, mut last) = (st.frame, 0, st.project.columns[st.col].cell(st.frame));
    set_hook(st, hook, Some(q));
    for f in home + 1..=end.max(home) {
        let cur = st.project.columns[st.col].cell(f);
        if cur == last { continue }
        last = cur;
        let Some((b, bw, bh)) = bytes(&st.project, st.col, f).filter(|b| (b.1, b.2) == (w, h)) else { break };
        let Some(p) = rig::track(&a, &b, bw, bh, x, y, size, size * 2) else { break };
        (x, y) = p;
        st.frame = f;
        set_hook(st, hook, Some((x - ox, y - oy)));
        a = b;
        n += 1;
    }
    st.frame = home;
    st.status = format!("Hook {hook}: tracked over {n} drawing(s)");
}

fn animate(st: &mut Studio, screen: Mat, from: Pos2, to: Pos2) {
    if from == to { return }
    let f = st.frame as f32;
    let Some(o) = st.project.object(st.obj) else { return };
    let parent = st.project.above(o.id, f);
    let inv = screen.mul(parent).inverse();
    let (a, b) = (inv.apply(from.x, from.y), inv.apply(to.x, to.y));
    let (kx, ky) = (if st.opt.lock_x { 0.0 } else { 1.0 }, if st.opt.lock_y { 0.0 } else { 1.0 });
    let (dx, dy) = ((b.0 - a.0) * kx, (b.1 - a.1) * ky);
    let mut d: Vec<(usize, f32)> = vec![];
    match st.opt.anim {
        AnimMode::Shear => d.extend([(SHEAR_X, dx / 500.0), (SHEAR_Y, dy / 500.0)]),
        _ => {
            let j = rig::joint(&st.project, st.obj, f);
            let (p, q) = (screen.inverse().apply(from.x, from.y), screen.inverse().apply(to.x, to.y));
            let (id, key) = (st.obj, st.prefs.auto_key);
            rig::set_joint(&mut st.project, id, f, (j.0 + (q.0 - p.0) * kx, j.1 + (q.1 - p.1) * ky), key);
            return;
        }
    }
    if st.opt.global_key && st.prefs.auto_key { key_all(st) }
    let (auto, id) = (st.prefs.auto_key, st.obj);
    if let Some(o) = st.project.object_mut(id) {
        for (c, dv) in d.into_iter().filter(|d| d.1 != 0.0) {
            // Keys hold the un-modified value; the modifier stack stays on top of it.
            let v = o.channels[c].base(f) + dv;
            o.channels[c].put(f, v, auto);
        }
    }
}

// ---------------------------------------------------------------- gimbal

/// Screen geometry of the gimbal: pivot and the directions of the axes positions are measured on.
struct Gimbal { o: Pos2, x: Vec2, y: Vec2 }
const ARROW: f32 = 96.0;
const RING: f32 = 64.0;
const BOX: f32 = 40.0;
impl Gimbal {
    fn diag(&self) -> Pos2 { self.o + (self.x + self.y).normalized() * 88.0 }
    fn hit(&self, p: Pos2) -> Option<Part> {
        let d = p - self.o;
        if d.length() <= 13.0 { return Some(Part::Free) }
        if p.distance(self.diag()) < 12.0 { return Some(Part::Scale) }
        for (a, s, m) in [(self.x, Part::ScaleX, Part::X), (self.y, Part::ScaleY, Part::Y)] {
            if p.distance(self.o + a * BOX) < 10.0 { return Some(s) }
            let t = d.dot(a);
            // Where the ring crosses an arrow, the arrow wins only outside the ring.
            if t > 10.0 && t < ARROW + 12.0 && (d - a * t).length() < 7.0 { return Some(m) }
        }
        ((d.length() - RING).abs() < 8.0).then_some(Part::Rot)
    }
}
fn gimbal(st: &Studio, screen: Mat) -> Option<Gimbal> {
    let f = st.frame as f32;
    let o = st.project.object(st.obj)?;
    let parent = screen.mul(st.project.above(o.id, f));
    let c = pp(screen.mul(st.project.world(st.obj, f)), (o.channels[CENTER_X].eval(f), o.channels[CENTER_Y].eval(f)));
    let m = parent.0;
    let dir = |x: f32, y: f32, d: Vec2| { let v = vec2(x, y); if v.length() > 1e-4 { v.normalized() } else { d } };
    // Up is the negative direction of the stage, as in every viewer the arrow points up.
    Some(Gimbal { o: c, x: dir(m[0], m[1], vec2(1.0, 0.0)), y: dir(-m[2], -m[3], vec2(0.0, -1.0)) })
}
fn draw_gimbal(st: &Studio, p: &egui::Painter, screen: Mat, resp: &egui::Response) {
    let Some(g) = gimbal(st, screen) else { return };
    let active = match (&st.view.act, &st.view.xform) {
        (Some(Action::Gimbal(x)), _) | (_, Some(x)) => Some(x.part),
        _ if resp.dragged() => None,
        _ => resp.hover_pos().and_then(|q| g.hit(q)),
    };
    let (red, green, blue) = (Color32::from_rgb(0xf0, 0x4a, 0x50), Color32::from_rgb(0x7f, 0xc0, 0x2e), Color32::from_rgb(0x4a, 0x90, 0xe8));
    // Pure flat colours: the handle in use turns lighter and slightly bigger, the rest stays quiet.
    let on = |part: Part| active == Some(part);
    let col = |part: Part, c: Color32| if on(part) { theme::mix(c, Color32::WHITE, 0.55) } else { c };
    let wide = |part: Part| if on(part) { 3.2_f32 } else { 2.2 };
    let grow = |part: Part, s: f32| if on(part) { s + 2.0 } else { s };
    p.circle_stroke(g.o, RING, Line::new(wide(Part::Rot), col(Part::Rot, blue)));
    for (a, m, s, c) in [(g.x, Part::X, Part::ScaleX, red), (g.y, Part::Y, Part::ScaleY, green)] {
        let (n, tip) = (a.rot90(), g.o + a * (ARROW + 8.0));
        let k = col(m, c);
        p.line_segment([g.o + a * 13.0, g.o + a * (ARROW - 6.0)], Line::new(wide(m), k));
        let w = grow(m, 6.0);
        p.add(Shape::convex_polygon(vec![tip, tip - a * 15.0 + n * w, tip - a * 15.0 - n * w], k, Line::NONE));
        p.rect_filled(Rect::from_center_size(g.o + a * BOX, Vec2::splat(grow(s, 11.0))), 3.5, col(s, c));
    }
    p.rect_filled(Rect::from_center_size(g.diag(), Vec2::splat(grow(Part::Scale, 12.0))), 4.0, col(Part::Scale, Color32::from_rgb(0xf0, 0xc0, 0x40)));
    let hub = if on(Part::Free) { Color32::WHITE } else { Color32::from_gray(0xc8) };
    p.circle_stroke(g.o, grow(Part::Free, 8.0), Line::new(2.0_f32, hub));
    p.circle_filled(g.o, 2.5, hub);
    if let Some(x) = &st.view.xform {
        let end = match x.part { Part::X | Part::ScaleX => Some(g.x), Part::Y | Part::ScaleY => Some(g.y), _ => None };
        if let Some(a) = end { p.line_segment([g.o - a * 4000.0, g.o + a * 4000.0], Line::new(1.0_f32, if a == g.x { red } else { green })); }
        if matches!(x.part, Part::Rot | Part::Scale | Part::ScaleX | Part::ScaleY) { p.extend(Shape::dashed_line(&[x.pivot, x.last], Line::new(1.0_f32, Color32::WHITE), 5.0, 4.0)); }
    }
}
fn start_xform(st: &Studio, screen: Mat, part: Part, at: Pos2) -> Option<Xform> {
    let f = st.frame as f32;
    let o = st.project.object(st.obj)?;
    let base = [POS_X, POS_Y, ROT, SCALE_X, SCALE_Y].map(|c| o.channels[c].base(f));
    Some(Xform { part, start: at, last: at, turn: 0.0, base, pivot: gimbal(st, screen)?.o, before: o.channels.clone(), obj: st.obj, global: st.opt.global_key && st.prefs.auto_key, typed: Default::default() })
}
/// What a typed number changes: added to a position or an angle, a factor for a size.
fn typed_values(st: &Studio, x: &Xform) -> Vec<(usize, f32)> {
    let Some(n) = x.typed.value() else { return vec![] };
    let (v, lx, ly) = (x.base, st.opt.lock_x, st.opt.lock_y);
    match x.part {
        // Without an axis, along X.
        Part::Free if lx && ly => vec![],
        Part::Free if !lx => vec![(POS_X, v[0] + n)],
        Part::X => vec![(POS_X, v[0] + n)],
        Part::Free | Part::Y => vec![(POS_Y, v[1] + n)],
        Part::Rot => vec![(ROT, v[2] + n)],
        Part::Scale => [(lx, SCALE_X, v[3]), (ly, SCALE_Y, v[4])].into_iter().filter(|e| !e.0).map(|e| (e.1, e.2 * n)).collect(),
        Part::ScaleX => vec![(SCALE_X, v[3] * n)],
        Part::ScaleY => vec![(SCALE_Y, v[4] * n)],
    }
}
/// The number being typed, beside the pointer: "Scale Y  -0.5".
fn draw_typed(st: &Studio, p: &egui::Painter) {
    let Some(x) = st.view.xform.as_ref().filter(|x| x.typed.on()) else { return };
    let (name, unit) = match x.part {
        Part::Free if st.opt.lock_x => ("Move Y", ""), Part::Free | Part::X => ("Move X", ""), Part::Y => ("Move Y", ""),
        Part::Rot => ("Rotate", "°"), Part::Scale => ("Scale", ""), Part::ScaleX => ("Scale X", ""), Part::ScaleY => ("Scale Y", ""),
    };
    let name = p.layout_no_wrap(name.into(), egui::FontId::proportional(12.5), theme::dim());
    let n = p.layout_no_wrap(format!("{}{unit}", x.typed.shown()), egui::FontId::proportional(14.0), theme::strong());
    let size = vec2(name.size().x + n.size().x.max(20.0) + 28.0, 28.0);
    let area = p.clip_rect().shrink(8.0);
    let at = (x.last + vec2(18.0, 18.0)).min(area.max - size).max(area.min);
    let r = Rect::from_min_size(at, size);
    p.rect(r, 9.0, theme::card(), Line::new(1.0_f32, theme::edge()));
    let (a, b) = (pos2(r.min.x + 10.0, r.center().y - name.size().y / 2.0), pos2(r.min.x + 18.0 + name.size().x, r.center().y - n.size().y / 2.0));
    p.galley(a, name, theme::dim());
    p.galley(b, n, theme::strong());
}
fn apply_xform(st: &mut Studio, screen: Mat, x: &mut Xform, to: Pos2) {
    let f = st.frame as f32;
    let Some(o) = st.project.object(x.obj) else { return };
    let inv = screen.mul(st.project.above(o.id, f)).inverse();
    let (a, b) = (inv.apply(x.start.x, x.start.y), inv.apply(to.x, to.y));
    let c = inv.apply(x.pivot.x, x.pivot.y);
    // Angles accumulate, so more than one turn is possible.
    let l = inv.apply(x.last.x, x.last.y);
    let ang = |p: Pt| (p.1 - c.1).atan2(p.0 - c.0).to_degrees();
    if x.last.distance(x.pivot) > 2.0 && to.distance(x.pivot) > 2.0 { x.turn += (ang(b) - ang(l) + 540.0).rem_euclid(360.0) - 180.0 }
    let moved = to != x.start || to != x.last;
    x.last = to;
    if !moved && !x.typed.on() { return }
    let (kx, ky) = (!st.opt.lock_x, !st.opt.lock_y);
    let g = gimbal(st, screen);
    let along = |v: Option<Vec2>| v.map_or(1.0, |v| { let (p, q) = ((x.start - x.pivot).dot(v), (to - x.pivot).dot(v)); if p.abs() < 4.0 { 1.0 } else { q / p } });
    let k = to.distance(x.pivot) / x.start.distance(x.pivot).max(8.0);
    let v = x.base;
    let d: Vec<(usize, f32)> = if x.typed.on() { typed_values(st, x) } else { match x.part {
        Part::Free => [(kx, (POS_X, v[0] + b.0 - a.0)), (ky, (POS_Y, v[1] + b.1 - a.1))].into_iter().filter(|e| e.0).map(|e| e.1).collect(),
        Part::X => vec![(POS_X, v[0] + b.0 - a.0)],
        Part::Y => vec![(POS_Y, v[1] + b.1 - a.1)],
        Part::Rot => vec![(ROT, v[2] + x.turn)],
        Part::Scale => [(kx, (SCALE_X, v[3] * k)), (ky, (SCALE_Y, v[4] * k))].into_iter().filter(|e| e.0).map(|e| e.1).collect(),
        Part::ScaleX => vec![(SCALE_X, v[3] * along(g.map(|g| g.x)))],
        Part::ScaleY => vec![(SCALE_Y, v[4] * along(g.map(|g| g.y)))],
    } };
    if d.is_empty() { return }
    if x.global { key_all(st); x.global = false }
    let auto = st.prefs.auto_key;
    if let Some(o) = st.project.object_mut(x.obj) { for (i, n) in d { if !o.channels[i].locked { o.channels[i].put(f, n, auto) } } }
}
/// G, R and S with the Animate tool: the transform follows the pointer until a click or Enter.
/// X and Y constrain it, a number typed replaces the pointer, Escape or a right click puts
/// everything back.
fn modal_transform(ui: &Ui, st: &mut Studio, resp: &egui::Response, screen: Mat, pos: Pos2) -> bool {
    let fresh = st.view.xform.is_none();
    if fresh && (st.tool != Tool::Animate || st.view.act.is_some() || !resp.contains_pointer() || ui.ctx().wants_keyboard_input() || st.prefs_capture) { return false }
    // The keys in their order: S, Y and 0.5 typed quickly can all come in the same frame. Those
    // used here are taken, the shortcuts of the app come after.
    let (mut part, mut axes, mut done) = (None, vec![], None);
    let mut typed = st.view.xform.as_ref().map(|x| x.typed.clone()).unwrap_or_default();
    ui.input_mut(|i| i.events.retain(|e| {
        let egui::Event::Key { key, physical_key, pressed: true, repeat, modifiers: m, .. } = e else { return true };
        if done.is_some() || m.command || m.ctrl || m.alt { return true }
        if fresh && part.is_none() {
            if *repeat || m.shift { return true }
            part = Some(match key { Key::G => Part::Free, Key::R => Part::Rot, Key::S => Part::Scale, _ => return true });
            return false;
        }
        match key {
            Key::X | Key::Y => if !repeat { axes.push(*key == Key::X) },
            Key::Enter | Key::Escape => done = Some(*key == Key::Enter),
            _ if *repeat && *key != Key::Backspace => return true,
            _ => return !typed.press(*key, *physical_key),
        }
        false
    }));
    if fresh {
        let Some(part) = part else { return false };
        st.stop();
        st.view.xform = start_xform(st, screen, part, pos);
    }
    let Some(mut x) = st.view.xform.take() else { return false };
    // The release of the button that was down when G, R or S was pressed is no answer.
    let (click, back) = ui.input(|i| (!fresh && i.pointer.primary_released(), i.pointer.secondary_pressed()));
    let (ok, cancel) = (click || done == Some(true), back || done == Some(false));
    if cancel || st.tool != Tool::Animate || st.obj != x.obj {
        if let Some(o) = st.project.object_mut(x.obj) { o.channels = x.before }
        return true;
    }
    for hit_x in axes {
        let (m, s) = if hit_x { (Part::X, Part::ScaleX) } else { (Part::Y, Part::ScaleY) };
        let scale = matches!(x.part, Part::Scale | Part::ScaleX | Part::ScaleY);
        if x.part == Part::Rot { continue }
        // Pressing the same axis again lifts the constraint; the other axis returns to its start.
        x.part = if x.part == m { Part::Free } else if x.part == s { Part::Scale } else if scale { s } else { m };
        x.restore(st);
    }
    if typed != x.typed { x.typed = typed; x.restore(st) }
    apply_xform(st, screen, &mut x, pos);
    ui.ctx().request_repaint();
    if !ok { st.view.xform = Some(x) } else { repeat::transformed(st, x.obj, &x.before) }
    true
}

#[cfg(test)]
mod steady_tests {
    use super::*;
    /// A pen moving at `speed` screen px/s for half a second, seen `rate` times a second.
    fn lag(amount: f32, speed: f32, rate: usize) -> f32 {
        let mut s = Steady::new(amount, (0.0, 0.0), 1.0, 1.0);
        let mut x = 0.0;
        for i in 1..=rate / 2 { x = s.follow(&[((i as f32 * speed / rate as f32, 0.0), 1.0)], 1.0 / rate as f32, false).0[0].0.0 }
        speed * 0.5 - x
    }
    #[test]
    fn every_smooth_setting_is_felt_at_every_speed_and_zero_follows_the_pen() {
        for v in [200.0, 1000.0, 3000.0] {
            assert_eq!(lag(0.0, v, 60), 0.0, "at 0 the line is under the pen");
            let l: Vec<f32> = [1.0, 2.0, 5.0, 10.0, 25.0, 50.0].iter().map(|s| lag(smooth_amount(*s), v, 60)).collect();
            assert!(l.windows(2).all(|w| w[1] > w[0]), "more smoothing, more steadying at {v} px/s: {l:?}");
            // A pen that reports often is steadied as much.
            let (a, b) = (lag(0.8, v, 60), lag(0.8, v, 240));
            assert!((a - b).abs() < a * 0.25, "{v} px/s: {a} at 60, {b} at 240");
            assert!(lag(0.95, v, 240) < Steady::REACH, "never far behind");
        }
        assert_eq!(smooth_amount(0.0), 0.0);
        assert!(smooth_amount(50.0) <= 0.9);
    }
    /// A shaky line comes out steadier, and ends where the pen did, along the way it went.
    #[test]
    fn a_shaky_line_is_steadied_to_its_end() {
        let draw = |amount: f32, path: &[Pt]| {
            let mut s = Steady::new(amount, path[0], 1.0, 1.0);
            let mut out = vec![path[0]];
            for (i, q) in path.iter().enumerate().skip(1) { out.extend(s.follow(&[(*q, 1.0 - i as f32 / path.len() as f32)], 1.0 / 200.0, i + 1 == path.len()).0.into_iter().map(|p| { assert!((0.0..=1.0).contains(&p.1)); p.0 })) }
            out
        };
        // 800 px/s, shaking by 3 px.
        let shaky: Vec<Pt> = (0..100).map(|i| (i as f32 * 4.0, if i / 3 % 2 == 0 { 3.0 } else { -3.0 })).collect();
        let rough = |l: &[Pt]| l.iter().map(|p| p.1 * p.1).sum::<f32>() / l.len() as f32;
        let (plain, some, most) = (draw(0.0, &shaky), draw(0.5, &shaky), draw(0.95, &shaky));
        assert_eq!(plain, shaky);
        assert!(rough(&some) < rough(&plain) * 0.75 && rough(&most) < rough(&plain) * 0.2, "{} {} {}", rough(&plain), rough(&some), rough(&most));
        assert_eq!(*most.last().unwrap(), *shaky.last().unwrap());
        // Along an arc or a wave, the end bends the way the line does: no hook, no corner.
        let paths: [Vec<Pt>; 2] = [
            (0..100).map(|i| { let a = i as f32 * 0.022; (260.0 * a.sin(), -130.0 * a.cos()) }).collect(),
            (0..100).map(|i| (i as f32 * 3.0, 40.0 * (i as f32 * 0.09).sin())).collect(),
        ];
        for path in &paths { for amount in [0.2, 0.6, 0.95] {
            let l = draw(amount, path);
            let turns: Vec<f32> = l.windows(3).filter_map(|w| { let (a, b) = (unit(w[1].0 - w[0].0, w[1].1 - w[0].1)?, unit(w[2].0 - w[1].0, w[2].1 - w[1].1)?); Some((a.0 * b.1 - a.1 * b.0).atan2(a.0 * b.0 + a.1 * b.1)) }).collect();
            assert!(turns.iter().all(|t| t.abs() < 0.35), "{amount}: {:?}", turns.iter().fold(0.0f32, |a, t| a.max(t.abs())));
            assert_eq!(*l.last().unwrap(), *path.last().unwrap());
        } }
    }
}

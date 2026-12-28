//! Out of peg: the drawings of the onion skin moved, turned and scaled over the one being drawn,
//! as sheets taken off their pegs. Only how they are shown changes: neither the drawings, nor the
//! layers, nor an export.
use crate::app::Studio;
use crate::canvas::{self, View};
use crate::icon_data as ic;
use crate::model::{Drawing, Mat, Project};
use crate::raster_tools as rt;
use crate::{icons, theme, widgets};
use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, Shape, Stroke as Line, Ui};
use serde::{Deserialize, Serialize};

type Pt = (f32, f32);

/// What a shift stays with when the playhead moves.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum By {
    /// The drawing that was moved, at whatever frame it shows in the onion skin.
    #[default] Drawing,
    /// The place in the onion skin: the first drawing before, the second after…
    Place,
    /// Nothing: changing frame puts every drawing back.
    Frame,
}
/// Which drawings move together.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Spread { #[default] One, Side, All }
/// Where two drawings aligned by a point meet.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Meet { #[default] Middle, Click }

pub const BY: [(By, &str, &str); 3] = [
    (By::Drawing, "Stay with the drawing", "Each drawing keeps its shift until Back on pegs, at every frame where the onion skin shows it"),
    (By::Place, "Stay in place", "The shift belongs to the place in the onion skin (1 before, 1 after…): the next drawings take it as the playhead moves"),
    (By::Frame, "Back on pegs", "Every drawing goes back on its pegs as soon as the frame changes"),
];
pub const SPREADS: [(Spread, &str, &str); 3] = [
    (Spread::One, "One drawing", "Only the drawing grabbed moves"),
    (Spread::Side, "Its side", "Every drawing before, or every drawing after, moves with the one grabbed"),
    (Spread::All, "All", "The whole onion skin moves"),
];
pub const MEETS: [(Meet, &str, &str); 2] = [
    (Meet::Middle, "In the middle", "Halfway between the two points"),
    (Meet::Click, "Where I click", "A third click says where, for a movement along an arc"),
];

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub by: By,
    pub spread: Spread,
    /// The same drawings of the other layers move too.
    pub layers: bool,
    pub meet: Meet,
    /// Shifts are written in the scene file.
    pub saved: bool,
    /// A reminder on the canvas while drawings are off their pegs.
    pub note: bool,
}
impl Default for Settings {
    fn default() -> Self { Settings { by: By::Drawing, spread: Spread::One, layers: false, meet: Meet::Middle, saved: false, note: true } }
}

/// What a shift is attached to, in its layer.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Key { Drawing(u32), Place(i32), Pin(usize) }
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Shift { pub obj: u32, pub key: Key, pub m: [f32; 6] }

/// One drawing shown by the onion skin of a layer.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Ghost { pub col: usize, pub obj: u32, pub frame: usize, pub drawing: u32, /** 0 before, 1 after. */ pub side: usize, pub place: Key, pub opacity: f32 }

#[derive(Default)]
pub struct Pegs {
    pub shifts: Vec<Shift>,
    /// Shown on their pegs for now, to compare.
    pub off: bool,
    /// Frame the shifts were last shown at.
    pub frame: usize,
    /// The next clicks point at the same detail on a drawing before and on one after.
    pub align: bool,
    points: Vec<(Ghost, Pt)>,
    sel: Option<(u32, Key)>,
    /// Extent of the selected drawing, kept as finding it reads every pixel.
    extent: Option<((u32, u32), [Pt; 4])>,
    presses: [Pos2; 2],
}
impl Pegs {
    fn find(&self, g: &Ghost) -> Option<usize> { self.shifts.iter().position(|s| s.obj == g.obj && (s.key == Key::Drawing(g.drawing) || s.key == g.place)) }
    fn stored(&self, g: &Ghost) -> Mat { self.find(g).map_or(Mat::ID, |i| Mat(self.shifts[i].m)) }
    /// How far off its place on the stage a drawing is shown.
    pub fn of(&self, g: &Ghost) -> Mat { if self.off { Mat::ID } else { self.stored(g) } }
    fn put(&mut self, g: &Ghost, by: By, m: Mat) {
        let home = m.0.iter().zip(Mat::ID.0).all(|(a, b)| (a - b).abs() < 1e-4);
        match self.find(g) {
            Some(i) if home => { self.shifts.remove(i); }
            Some(i) => self.shifts[i].m = m.0,
            None if home => {}
            None => self.shifts.push(Shift { obj: g.obj, key: if by == By::Place { g.place } else { Key::Drawing(g.drawing) }, m: m.0 }),
        }
    }
    /// Everything back on its pegs.
    pub fn back(&mut self) { self.shifts.clear(); self.off = false; self.points.clear() }
    /// Shifts read from a scene file, without what could not be shown.
    pub fn load(&mut self, l: Vec<Shift>, frame: usize) {
        *self = Pegs { shifts: l, frame, ..Default::default() };
        self.shifts.retain(|s| s.m.iter().all(|v| v.is_finite()) && Mat(s.m).factor() > 1e-3);
    }
}

/// The drawings the onion skin of a layer shows, the nearest first and pinned frames last.
pub fn ghosts(pr: &Project, v: &View, col: usize, frame: usize) -> Vec<Ghost> {
    let Some(c) = pr.columns.get(col).filter(|_| pr.shown(col)) else { return vec![] };
    let mut targets: Vec<(i32, usize)> = canvas::onion_targets(pr, col, frame, v.onion_exposed).into_iter().filter(|t| v.marks.contains(&t.0)).collect();
    targets.sort_by_key(|t| t.0.abs());
    // A held drawing that has not moved is the same picture: it is shown once.
    let pose = |f: usize| (c.cell(f), pr.world(c.obj, f as f32).0.map(|x| (x * 100.0) as i32));
    let mut seen = vec![pose(frame)];
    let mut n = [0, 0];
    let mut out = vec![];
    let ghost = |frame: usize, side: usize, place: Key, opacity: f32| c.cell(frame).map(|drawing| Ghost { col, obj: c.obj, frame, drawing, side, place, opacity });
    for (k, f) in targets {
        let q = pose(f);
        if seen.contains(&q) { continue }
        seen.push(q);
        let s = (k > 0) as usize;
        n[s] += 1;
        // At 0 it is not there at all: nothing to take with the tool either.
        out.extend(ghost(f, s, Key::Place(n[s] * k.signum()), v.onion_opacity * v.onion_level(k, n[s])).filter(|g| g.opacity > 0.0));
    }
    out.extend(v.onion_fixed.iter().filter(|f| **f != frame).filter_map(|f| ghost(*f, (*f > frame) as usize, Key::Pin(*f), v.onion_opacity)));
    out
}
/// Every drawing in the onion skins now, those of the layer in hand first.
fn all(st: &Studio) -> Vec<Ghost> {
    if !st.view.onion { return vec![] }
    let n = st.project.columns.len();
    std::iter::once(st.col).chain((0..n).rev().filter(|c| *c != st.col)).filter(|c| *c < n && st.project.skinned(*c))
        .flat_map(|c| ghosts(&st.project, &st.view, c, st.frame)).collect()
}
/// The drawings that move with this one.
fn with(st: &Studio, g: &Ghost, spread: Spread) -> Vec<Ghost> {
    all(st).into_iter().filter(|o| (st.prefs.peg.layers || o.col == g.col) && match spread {
        Spread::One => o.place == g.place,
        Spread::Side => o.side == g.side,
        Spread::All => true,
    }).collect()
}
/// The drawing under a point of the screen: on a line first, then ever further round it.
fn hit(st: &Studio, screen: Mat, at: Pos2) -> Option<Ghost> {
    let (l, inv) = (all(st), screen.inverse());
    for r in [0.0, 3.0, 6.0, 10.0] {
        for i in 0..if r == 0.0 { 1 } else { 12 } {
            let d = egui::Vec2::angled(i as f32 / 12.0 * std::f32::consts::TAU) * r;
            let w = inv.apply(at.x + d.x, at.y + d.y);
            let found = l.iter().find(|g| { let q = st.view.pegs.of(g).inverse().apply(w.0, w.1); canvas::opaque(&st.project, g.col, g.frame, q) });
            if let Some(g) = found { return Some(*g) }
        }
    }
    None
}
/// What is drawn on a drawing, as a box; its whole canvas when it is empty.
fn extent(d: &Drawing, pr: &Project) -> [Pt; 4] {
    let around = |w: u32, h: u32, full: &dyn Fn(usize) -> bool| {
        let (mut a, mut b, mut c, mut e) = (w, h, 0, 0);
        for y in 0..h {
            for x in 0..w { if full((y * w + x) as usize) { (a, b, c, e) = (a.min(x), b.min(y), c.max(x + 1), e.max(y + 1)) } }
        }
        let (x, y) = (w as f32 / 2.0, h as f32 / 2.0);
        if c == 0 { (-x, -y, x, y) } else { (a as f32 - x, b as f32 - y, c as f32 - x, e as f32 - y) }
    };
    let (w, h) = (pr.width as f32 / 2.0, pr.height as f32 / 2.0);
    let b = match d {
        Drawing::Raster(r) => around(r.w, r.h, &|i| r.px[i * 4 + 3] > 0),
        Drawing::Toonz(c) => around(c.w, c.h, &|i| c.px[i] != rt::EMPTY),
        Drawing::Vector(v) => {
            let l: Vec<usize> = (0..v.strokes.len()).collect();
            canvas::vbox(v, &l).map_or((-w, -h, w, h), |b| (b[0].0, b[0].1, b[2].0, b[2].1))
        }
    };
    [(b.0, b.1), (b.2, b.1), (b.2, b.3), (b.0, b.3)]
}
/// The selected drawing, if the onion skin still shows it.
fn selected(st: &Studio) -> Option<Ghost> {
    let s = st.view.pegs.sel?;
    all(st).into_iter().find(|g| (g.obj, g.place) == s)
}
fn select(st: &mut Studio, g: &Ghost) { (st.view.pegs.sel, st.view.pegs.extent) = (Some((g.obj, g.place)), None) }
/// Box of the selected drawing in its own space, and from there to the stage. It stands a little
/// away from the lines, and is never so small that its handles hide the drawing.
fn frame_of(st: &Studio, g: &Ghost, screen: Mat) -> Option<([Pt; 4], Mat)> {
    let e = st.view.pegs.extent.filter(|e| e.0 == (g.obj, g.drawing))?.1;
    let m = st.view.pegs.of(g).mul(st.project.world(g.obj, g.frame as f32));
    let k = screen.mul(m).factor().max(1e-4);
    let pad = |a: f32, b: f32| ((44.0 / k - (b - a)) / 2.0).max(6.0 / k);
    let (x, y) = (pad(e[0].0, e[2].0), pad(e[0].1, e[2].1));
    let (a, b, c, d) = (e[0].0 - x, e[0].1 - y, e[2].0 + x, e[2].1 + y);
    Some(([(a, b), (c, b), (c, d), (a, d)], m))
}

#[derive(Clone, Copy)]
enum Grab { Move, Turn(Pt), Scale(Pt) }
/// Drawings being moved, always from where they started. Points are on the stage.
pub struct Drag { grab: Grab, start: Pt, set: Vec<(Ghost, Mat)> }

/// The pointer went down with the tool in hand.
pub fn press(st: &mut Studio, at: Pos2, screen: Mat) -> Option<Drag> {
    let p = &mut st.view.pegs;
    p.presses = [at, p.presses[0]];
    st.stop();
    let w = screen.inverse().apply(at.x, at.y);
    if all(st).is_empty() {
        st.status = if st.view.onion { "Out of peg: the onion skin shows no other drawing here" } else { "Out of peg moves the drawings of the onion skin: show it first" }.into();
        return None;
    }
    if st.view.pegs.align { align(st, screen, at, w); return None }
    st.view.pegs.off = false;
    // The handles of the drawing in hand come before what lies under them.
    let cur = selected(st);
    if let Some((g, (b, m))) = cur.and_then(|g| Some((g, frame_of(st, &g, screen)?))) {
        let (c, knob) = canvas::handles(b, screen.mul(m));
        let mid = canvas::centroid(b);
        let grab = if knob.distance(at) < 10.0 { Some(Grab::Turn(m.apply(mid.0, mid.1))) }
            else { (0..4).find(|i| c[*i].distance(at) < 10.0).map(|i| { let o = b[(i + 2) % 4]; Grab::Scale(m.apply(o.0, o.1)) }) };
        if let Some(grab) = grab { return Some(start(st, &g, grab, w)) }
    }
    // Away from every line, the drawing in hand goes on being moved.
    let Some(g) = hit(st, screen, at).or(cur) else { st.status = "Out of peg: press on a line of the onion skin to move its drawing".into(); return None };
    if cur != Some(g) || st.view.pegs.extent.is_none() { select(st, &g) }
    Some(start(st, &g, Grab::Move, w))
}
fn start(st: &Studio, g: &Ghost, grab: Grab, w: Pt) -> Drag {
    Drag { grab, start: w, set: with(st, g, st.prefs.peg.spread).into_iter().map(|g| (g, st.view.pegs.stored(&g))).collect() }
}
/// Follow the pointer. Shift keeps a move straight and turns by steps of 15°.
pub fn drag(st: &mut Studio, d: &Drag, w: Pt, shift: bool) {
    let about = |c: Pt, m: Mat| Mat::translate(c.0, c.1).mul(m).mul(Mat::translate(-c.0, -c.1));
    let m = match d.grab {
        Grab::Move => {
            let (x, y) = (w.0 - d.start.0, w.1 - d.start.1);
            if !shift { Mat::translate(x, y) } else if x.abs() > y.abs() { Mat::translate(x, 0.0) } else { Mat::translate(0.0, y) }
        }
        Grab::Turn(c) => {
            let a = ((w.1 - c.1).atan2(w.0 - c.0) - (d.start.1 - c.1).atan2(d.start.0 - c.0)).to_degrees();
            about(c, Mat::rotate(if shift { (a / 15.0).round() * 15.0 } else { a }))
        }
        Grab::Scale(c) => {
            let (x, y) = (d.start.0 - c.0, d.start.1 - c.1);
            let k = ((w.0 - c.0) * x + (w.1 - c.1) * y) / (x * x + y * y).max(1e-3);
            about(c, Mat::scale(k.clamp(0.05, 20.0)))
        }
    };
    for (g, base) in &d.set { st.view.pegs.put(g, st.prefs.peg.by, m.mul(*base)) }
}
pub fn cancel(st: &mut Studio, d: &Drag) { for (g, base) in &d.set { st.view.pegs.put(g, st.prefs.peg.by, *base) } }
/// A double click on the same spot puts the drawing in hand back on its pegs.
pub fn double_click(st: &mut Studio) {
    let p = &st.view.pegs;
    if p.align || p.presses[0].distance(p.presses[1]) > 8.0 { return }
    let Some(g) = selected(st) else { return };
    for g in with(st, &g, st.prefs.peg.spread) { st.view.pegs.put(&g, By::Drawing, Mat::ID) }
}
/// The same detail on a drawing before, then on one after (or the other way round): both come
/// together on it.
fn align(st: &mut Studio, screen: Mat, at: Pos2, w: Pt) {
    st.view.pegs.off = false;
    let l = all(st);
    // A drawing left the onion skin since: from the start.
    if st.view.pegs.points.iter().any(|(g, _)| !l.contains(g)) { st.view.pegs.points.clear() }
    let n = st.view.pegs.points.len();
    if n < 2 {
        let other = st.view.pegs.points.first().map(|p| 1 - p.0.side);
        // On no line: the nearest drawing of that side (before, to begin with).
        let near = |side: usize| l.iter().find(|g| g.side == side && g.col == st.col).or(l.iter().find(|g| g.side == side)).copied();
        if near(0).is_none() || near(1).is_none() { st.status = "Aligning needs a drawing before and one after in the onion skin".into(); return }
        let Some(g) = hit(st, screen, at).filter(|g| other.is_none_or(|s| s == g.side)).or(near(other.unwrap_or(0))) else { return };
        st.view.pegs.points.push((g, w));
        if n == 0 || st.prefs.peg.meet == Meet::Click { return }
    }
    let (a, b) = (st.view.pegs.points[0], st.view.pegs.points[1]);
    let to = if n == 2 { w } else { ((a.1.0 + b.1.0) / 2.0, (a.1.1 + b.1.1) / 2.0) };
    // The whole onion skin cannot go both ways: its two sides then come together.
    let spread = if st.prefs.peg.spread == Spread::One { Spread::One } else { Spread::Side };
    for (g, p) in [a, b] {
        let d = Drag { grab: Grab::Move, start: p, set: with(st, &g, spread).into_iter().map(|g| (g, st.view.pegs.stored(&g))).collect() };
        drag(st, &d, to, false);
    }
    (st.view.pegs.align, st.view.pegs.points) = (false, vec![]);
}
/// What the next click of an alignment is for.
fn hint(st: &Studio) -> &'static str {
    match st.view.pegs.points.len() { 0 => "Click a detail on a drawing before or after", 1 => "Click the same detail on the other side", _ => "Click where they meet" }
}

/// Kept up every frame, before anything is drawn.
pub fn update(st: &mut Studio) {
    let tool = st.tool == crate::tools::Tool::OutOfPeg;
    if st.view.pegs.frame != st.frame {
        if st.prefs.peg.by == By::Frame { st.view.pegs.back() }
        st.view.pegs.frame = st.frame;
        st.view.pegs.points.clear();
    }
    if !tool { (st.view.pegs.align, st.view.pegs.sel) = (false, None); st.view.pegs.points.clear(); return }
    let Some(g) = selected(st) else { return };
    let key = (g.obj, g.drawing);
    if st.view.pegs.extent.is_none_or(|e| e.0 != key) {
        st.view.pegs.extent = st.project.drawing(g.col, g.frame).map(|d| (key, extent(d, &st.project)));
    }
}
pub fn overlay(st: &Studio, p: &egui::Painter, screen: Mat, pointer: Option<Pos2>) {
    let on = |w: Pt| { let (x, y) = screen.apply(w.0, w.1); pos2(x, y) };
    let tint = |side: usize| theme::rgb(st.view.tex.tints[side]);
    if st.view.pegs.align {
        let l = &st.view.pegs.points;
        let mut line: Vec<Pos2> = l.iter().map(|q| on(q.1)).collect();
        line.extend(pointer.filter(|_| !l.is_empty()));
        for s in line.windows(2) { p.extend(Shape::dashed_line(s, Line::new(1.0_f32, Color32::from_white_alpha(170)), 5.0, 4.0)); }
        for (g, w) in l { p.circle(on(*w), 5.0, tint(g.side), Line::new(1.5_f32, Color32::WHITE)); }
        return;
    }
    let Some((g, (b, m))) = selected(st).and_then(|g| Some((g, frame_of(st, &g, screen)?))) else { return };
    let (c, knob) = canvas::handles(b, screen.mul(m));
    let line = Line::new(1.5_f32, tint(g.side));
    p.add(Shape::closed_line(c.to_vec(), line));
    p.line_segment([c[0] + (c[1] - c[0]) * 0.5, knob], line);
    for q in c { p.rect(Rect::from_center_size(q, vec2(9.0, 9.0)), 2.0, Color32::WHITE, line); }
    p.circle(knob, 5.0, Color32::WHITE, line);
}
/// Reminder that drawings are off their pegs, and the way back.
pub fn note(ui: &Ui, st: &mut Studio, area: Rect) {
    let aligning = st.view.pegs.align;
    let shifted = st.prefs.peg.note && !st.view.pegs.shifts.is_empty() && st.view.onion && !st.playing;
    if !aligning && !shifted { return }
    let mut act = None;
    egui::Area::new(egui::Id::new("out of peg")).order(egui::Order::Middle).pivot(egui::Align2::CENTER_TOP).fixed_pos(area.center_top() + vec2(0.0, 12.0)).show(ui.ctx(), |ui| {
        egui::Frame::none().fill(theme::card()).rounding(12.0).stroke(Line::new(1.0_f32, theme::edge())).inner_margin(egui::Margin::symmetric(10.0, 5.0)).show(ui, |ui| ui.horizontal(|ui| {
            icons::inline(ui, &ic::TOOL_OUT_OF_PEG);
            if aligning {
                ui.label(hint(st));
                if icons::btn(ui, &ic::X, "Stop aligning").clicked() { act = Some(0) }
                return;
            }
            ui.label("Out of peg");
            if icons::labeled(ui, &ic::LOOP_BACK, "Back on pegs").clicked() { act = Some(1) }
        }));
    });
    match act {
        Some(0) => { st.view.pegs.align = false; st.view.pegs.points.clear() }
        Some(_) => st.view.pegs.back(),
        None => {}
    }
}
/// Pick the tool up to align two drawings.
pub fn start_align(st: &mut Studio) {
    st.set_tool(crate::tools::Tool::OutOfPeg);
    st.view.pegs.points.clear();
    st.view.pegs.align = true;
}
/// The tool's settings, in Tool Properties and the options bar.
pub fn options(ui: &mut Ui, st: &mut Studio) {
    if icons::labeled(ui, &ic::PIVOT_CURSOR, "Align two drawings").on_hover_text("Click the same detail on a drawing before and on one after: they come together on it").clicked() { start_align(st) }
    let s = &mut st.prefs.peg;
    combo(ui, "Moves", "peg-spread", &mut s.spread, &SPREADS);
    combo(ui, "Aligned", "peg-meet", &mut s.meet, &MEETS);
    combo(ui, "On another frame", "peg-by", &mut s.by, &BY);
    widgets::check(ui, &mut s.layers, "All layers").on_hover_text("The same drawings of the other layers move too");
    ui.add_enabled_ui(!st.view.pegs.shifts.is_empty(), |ui| if icons::labeled(ui, &ic::LOOP_BACK, "Back on pegs").clicked() { st.view.pegs.back() });
}
fn combo<T: PartialEq + Copy>(ui: &mut Ui, label: &str, id: &str, v: &mut T, l: &[(T, &str, &str)]) {
    let mut list = |ui: &mut Ui| {
        let now = l.iter().find(|x| x.0 == *v).map_or("", |x| x.1);
        egui::ComboBox::from_id_salt(id).width(120.0).selected_text(now).show_ui(ui, |ui| for (x, name, tip) in l { ui.selectable_value(v, *x, *name).on_hover_text(*tip); });
    };
    if ui.layout().is_horizontal() { ui.label(egui::RichText::new(label).color(theme::dim())); list(ui) } else { widgets::row(ui, label, None, list); }
}
/// Every choice, in Preferences.
pub fn preferences(ui: &mut Ui, st: &mut Studio) {
    let s = &mut st.prefs.peg;
    widgets::group(ui, "Out of peg", |ui| {
        widgets::row(ui, "When the frame changes", None, |ui| widgets::choose(ui, &mut s.by, &BY));
        widgets::note(ui, "For the drawings moved from now on. Neither the drawings themselves nor the exports ever change.");
        widgets::row(ui, "What moves", None, |ui| widgets::choose(ui, &mut s.spread, &SPREADS));
        widgets::check(ui, &mut s.layers, "Move the same drawings of all layers together");
        widgets::row(ui, "Aligned drawings meet", None, |ui| widgets::choose(ui, &mut s.meet, &MEETS));
        widgets::check(ui, &mut s.saved, "Save the shifts in the scene file");
        widgets::note(ui, "Off, a scene opens with every drawing on its pegs.");
        widgets::check(ui, &mut s.note, "Remind me on the canvas while drawings are off their pegs");
        if icons::labeled(ui, &ic::LOOP_BACK, "Default settings").clicked() { *s = Settings::default() }
    });
}
/// The first drawings before and after moved apart, for the pictures of the documentation.
#[cfg(test)]
pub fn sample(st: &mut Studio) {
    let l = all(st);
    for (side, x, y, turn) in [(1, 90.0, 0.0, 0.0), (0, -130.0, -330.0, -12.0)] {
        let Some(g) = l.iter().find(|g| g.side == side) else { continue };
        st.view.pegs.put(g, By::Drawing, Mat::translate(x, y).mul(Mat::rotate(turn)));
        select(st, g);
    }
}

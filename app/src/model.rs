//! Scene data: levels, drawings, stage objects (columns / pegs / cameras) and the project.
use crate::curve::Channel;
use crate::loop_tool::{Column, STOP};
use crate::media::{Clip, Sound};
use crate::node_fx::Graph;
use crate::raster_tools::Cm;
use crate::sheet::Sheet;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{atomic::{AtomicU64, Ordering}, Arc};

/// Content ids let texture caches and undo compare drawings without touching pixels.
pub fn new_uid() -> u64 {
    static N: AtomicU64 = AtomicU64::new(1);
    N.fetch_add(1, Ordering::Relaxed)
}

/// Premultiplied RGBA8.
#[derive(Clone)]
pub struct Raster { pub uid: u64, pub w: u32, pub h: u32, pub px: Sheet<u8> }

impl Raster {
    pub fn new(w: u32, h: u32) -> Self { Self { uid: new_uid(), w, h, px: Sheet::blank(w, h) } }
    /// From the pixels of the whole canvas.
    pub fn of(w: u32, h: u32, px: Vec<u8>) -> Self { Self { uid: new_uid(), w, h, px: Sheet::new(w, h, px) } }
    /// The drawn part and where it is on the canvas; none when nothing is drawn.
    pub fn pixmap(&self) -> Option<(i32, i32, tiny_skia::PixmapRef<'_>)> {
        let [x, y, w, h] = self.px.area();
        Some((x as i32, y as i32, tiny_skia::PixmapRef::from_bytes(self.px.stored(), w, h)?))
    }
    pub fn at(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * self.w as usize + x as usize) * 4;
        std::array::from_fn(|k| self.px[i + k])
    }
}

/// Points are [x, y, width] in stage units, origin at the centre.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct VStroke {
    pub pts: Vec<[f32; 3]>,
    pub style: usize,
    pub fill: bool,
    /// Extra contours of a fill.
    #[serde(default)]
    pub holes: Vec<Vec<[f32; 3]>>,
    /// Non-zero fill rule (type outlines); other fills are even-odd.
    #[serde(default)]
    pub winding: bool,
    /// Bezier control points, present once the stroke was opened in the control point editor.
    #[serde(default)]
    pub nodes: Vec<BezNode>,
    #[serde(default)]
    pub group: u32,
}
impl VStroke {
    pub fn line(pts: Vec<[f32; 3]>, style: usize) -> Self {
        VStroke { pts, style, fill: false, holes: vec![], winding: false, nodes: vec![], group: 0 }
    }
    /// Apply a map to every point, contour and handle.
    pub fn map(&mut self, m: Mat, width: f32) {
        for p in self.pts.iter_mut().chain(self.holes.iter_mut().flatten()) {
            (p[0], p[1]) = m.apply(p[0], p[1]);
            p[2] *= width;
        }
        for n in &mut self.nodes {
            let at = m.apply(n.p[0], n.p[1]);
            for h in [&mut n.l, &mut n.r] { let q = m.apply(n.p[0] + h[0], n.p[1] + h[1]); *h = [q.0 - at.0, q.1 - at.1] }
            n.p = [at.0, at.1, n.p[2] * width];
        }
    }
}

/// Handles are offsets from the point.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct BezNode { pub p: [f32; 3], pub l: [f32; 2], pub r: [f32; 2], pub smooth: bool }

/// Its strokes change through `Drawing::edit_vector` only.
#[derive(Clone)]
pub struct Vector {
    pub uid: u64,
    pub strokes: Vec<VStroke>,
    /// The strokes as a scene file stores them; every edit clears it.
    pub packed: std::sync::OnceLock<Arc<Vec<u8>>>,
}
impl Vector { pub fn of(strokes: Vec<VStroke>) -> Self { Vector { uid: new_uid(), strokes, packed: Default::default() } } }

#[derive(Clone, Serialize, Deserialize)]
pub enum Drawing { Raster(Arc<Raster>), Vector(Arc<Vector>), Toonz(Arc<Cm>) }

impl Drawing {
    pub fn uid(&self) -> u64 { match self { Drawing::Raster(r) => r.uid, Drawing::Vector(v) => v.uid, Drawing::Toonz(c) => c.uid } }
    /// An independent copy: editing one never touches the other.
    pub fn duplicate(&self) -> Drawing {
        match self {
            Drawing::Raster(r) => Drawing::Raster(Arc::new(Raster { uid: new_uid(), ..(**r).clone() })),
            Drawing::Vector(v) => Drawing::Vector(Arc::new(Vector { uid: new_uid(), ..(**v).clone() })),
            Drawing::Toonz(c) => Drawing::Toonz(Arc::new(Cm { uid: new_uid(), ..(**c).clone() })),
        }
    }
    pub fn edit_vector(&mut self) -> Option<&mut Vector> {
        match self {
            Drawing::Vector(v) => {
                let v = Arc::make_mut(v);
                v.uid = new_uid();
                v.packed.take();
                Some(v)
            }
            _ => None,
        }
    }
    pub fn edit_toonz(&mut self) -> Option<&mut Cm> {
        match self {
            Drawing::Toonz(c) => {
                let c = Arc::make_mut(c);
                c.uid = new_uid();
                Some(c)
            }
            _ => None,
        }
    }
    pub fn edit_raster(&mut self) -> Option<&mut Raster> {
        match self {
            Drawing::Raster(r) => {
                let r = Arc::make_mut(r);
                r.uid = new_uid();
                Some(r)
            }
            _ => None,
        }
    }
}
impl Drawing {
    /// Let go of the empty canvas round what is drawn. The picture, and its number, stay the same.
    pub fn trim(&mut self) {
        match self {
            Drawing::Raster(r) => if r.px.loose() { Arc::make_mut(r).px.trim() },
            Drawing::Toonz(c) => if c.px.loose() { Arc::make_mut(c).px.trim() },
            Drawing::Vector(_) => {}
        }
    }
    /// Memory its pixels take, in bytes.
    #[cfg(test)]
    pub fn bytes(&self) -> usize { match self { Drawing::Raster(r) => r.px.bytes(), Drawing::Toonz(c) => c.px.bytes(), Drawing::Vector(_) => 0 } }
}
impl PartialEq for Drawing { fn eq(&self, o: &Self) -> bool { self.uid() == o.uid() } }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum LevelKind { Raster, Vector, Toonz }
impl LevelKind {
    pub const ALL: [LevelKind; 3] = [LevelKind::Vector, LevelKind::Raster, LevelKind::Toonz];
    pub fn name(self) -> &'static str { match self { LevelKind::Vector => "Vector", LevelKind::Raster => "Raster", LevelKind::Toonz => "Toon Raster" } }
    /// What the kind is good for, in a sentence or two.
    pub fn about(self) -> &'static str {
        match self {
            LevelKind::Vector => "Vector: resolution-independent paths and curves. They scale without ever pixelating, and stay editable through control points and handles.",
            LevelKind::Raster => "Raster: a standard pixel canvas. Best for textured brushes, painterly shading, blending and organic brushwork.",
            LevelKind::Toonz => "Toon Raster: a palette-indexed bitmap for animation, as in Tahoma2D and OpenToonz. Ink lines and fills stay linked to a live palette, so a colour can be changed across every frame at any time.",
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Level { pub name: String, pub kind: LevelKind, pub drawings: BTreeMap<u32, Drawing>,
    /// Hook number → position per drawing, in stage units.
    #[serde(default)]
    pub hooks: BTreeMap<u32, BTreeMap<u32, [f32; 2]>>,
    /// Canvas of new drawings when it is not the camera's.
    #[serde(default)]
    pub frame: Option<[u32; 2]>,
    /// The level's own styles (Toonz raster and vector levels paint with them): a new level has
    /// one, black. Scenes from before keep their shared palette, copied into every level.
    #[serde(default)]
    pub palette: Vec<[u8; 4]> }
/// The one style of a new level.
pub const INK: [u8; 4] = [0, 0, 0, 255];

impl Level {
    pub fn next_number(&self) -> u32 { self.drawings.keys().next_back().map_or(1, |n| n + 1) }
    pub fn add_blank(&mut self, w: u32, h: u32) -> u32 {
        let n = self.next_number();
        let d = match self.kind {
            LevelKind::Raster => Drawing::Raster(Arc::new(Raster::new(w, h))),
            LevelKind::Toonz => Drawing::Toonz(Arc::new(Cm::new(w, h))),
            LevelKind::Vector => Drawing::Vector(Arc::new(Vector::of(vec![]))),
        };
        self.drawings.insert(n, d);
        n
    }
    pub fn duplicate(&mut self, n: u32) -> Option<u32> {
        let d = self.drawings.get(&n)?.duplicate();
        let k = self.next_number();
        self.drawings.insert(k, d);
        for h in self.hooks.values_mut() { if let Some(p) = h.get(&n).copied() { h.insert(k, p); } }
        Some(k)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum ObjKind { Column, Peg, Camera, Group }

pub const POS_X: usize = 0;
pub const POS_Y: usize = 1;
pub const ROT: usize = 2;
pub const SCALE_X: usize = 3;
pub const SCALE_Y: usize = 4;
pub const OPACITY: usize = 5;
pub const SHEAR_X: usize = 6;
pub const SHEAR_Y: usize = 7;
pub const CENTER_X: usize = 8;
pub const CENTER_Y: usize = 9;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct StageObject { pub id: u32, pub name: String, pub kind: ObjKind, pub parent: Option<u32>, pub channels: Vec<Channel>,
    /// Hook of the parent column this object follows.
    #[serde(default)]
    pub parent_hook: Option<u32>,
    /// Inverse kinematics stops here.
    #[serde(default)]
    pub pinned: bool }

impl StageObject {
    pub fn new(id: u32, name: String, kind: ObjKind) -> Self {
        let c = |n: &str, col, d| Channel::new(n, col, d, -1e6, 1e6);
        let mut channels = vec![
            c("Position X", [235, 80, 80], 0.0),
            c("Position Y", [110, 200, 70], 0.0),
            c("Rotation", [80, 140, 240], 0.0),
            c("Scale X", [240, 150, 60], 100.0),
            c("Scale Y", [80, 205, 190], 100.0),
            c("Opacity", [215, 215, 215], 100.0),
            c("Shear X", [200, 100, 220], 0.0),
            c("Shear Y", [150, 120, 250], 0.0),
            c("Center X", [230, 210, 80], 0.0),
            c("Center Y", [160, 170, 90], 0.0),
        ];
        channels[OPACITY].min = 0.0;
        channels[OPACITY].max = 100.0;
        for i in SHEAR_X..=CENTER_Y { channels[i].visible = false }
        Self { id, name, kind, parent: None, channels, parent_hook: None, pinned: false }
    }
    fn local(&self, f: f32) -> Mat {
        let v = |i: usize| self.channels[i].eval(f);
        Mat::translate(v(POS_X) + v(CENTER_X), v(POS_Y) + v(CENTER_Y))
            .mul(Mat::rotate(v(ROT)))
            .mul(Mat([1.0, v(SHEAR_Y), v(SHEAR_X), 1.0, 0.0, 0.0]))
            .mul(Mat([v(SCALE_X) / 100.0, 0.0, 0.0, v(SCALE_Y) / 100.0, 0.0, 0.0]))
            .mul(Mat::translate(-v(CENTER_X), -v(CENTER_Y)))
    }
    pub fn has_key(&self, f: f32) -> bool { self.channels.iter().any(|c| c.key_at(f).is_some()) }
}

/// x' = a*x + c*y + e, y' = b*x + d*y + f
#[derive(Clone, Copy, Debug)]
pub struct Mat(pub [f32; 6]);
impl Mat {
    pub const ID: Mat = Mat([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    pub fn translate(x: f32, y: f32) -> Mat { Mat([1.0, 0.0, 0.0, 1.0, x, y]) }
    pub fn scale(s: f32) -> Mat { Mat([s, 0.0, 0.0, s, 0.0, 0.0]) }
    pub fn rotate(deg: f32) -> Mat { let (s, c) = deg.to_radians().sin_cos(); Mat([c, s, -s, c, 0.0, 0.0]) }
    pub fn mul(self, o: Mat) -> Mat {
        let ([a, b, c, d, e, f], p) = (self.0, o.0);
        Mat([
            a * p[0] + c * p[1], b * p[0] + d * p[1],
            a * p[2] + c * p[3], b * p[2] + d * p[3],
            a * p[4] + c * p[5] + e, b * p[4] + d * p[5] + f,
        ])
    }
    pub fn apply(self, x: f32, y: f32) -> (f32, f32) {
        let m = self.0;
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }
    /// Identity when the matrix is singular (e.g. scale animated to zero).
    pub fn inverse(self) -> Mat {
        let [a, b, c, d, e, f] = self.0;
        let det = a * d - b * c;
        if det.abs() < 1e-9 { return Mat::ID }
        Mat([d / det, -b / det, -c / det, a / det, (c * f - d * e) / det, (b * e - a * f) / det])
    }
    /// Average linear scale.
    pub fn factor(self) -> f32 { let m = self.0; (m[0] * m[3] - m[1] * m[2]).abs().sqrt() }
    pub fn skia(self) -> tiny_skia::Transform {
        let m = self.0;
        tiny_skia::Transform::from_row(m[0], m[1], m[2], m[3], m[4], m[5])
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub background: [u8; 4],
    pub range: Option<(usize, usize)>,
    pub levels: BTreeMap<u32, Level>,
    /// Bottom layer first.
    pub columns: Vec<Column>,
    pub objects: Vec<StageObject>,
    pub camera: u32,
    /// Level styles: vector strokes refer to these by index, so recolouring is live.
    pub palette: Vec<[u8; 4]>,
    pub graph: Graph,
    #[serde(default)]
    pub profile: Profile,
    #[serde(default)]
    pub sounds: Vec<Sound>,
    #[serde(default)]
    pub groups: Vec<crate::groups::Group>,
    /// How the scene was being looked at when saved: playhead, layer, onion skin and viewer
    /// helpers. Written on save, read back on open.
    #[serde(default)]
    pub scene: SceneState,
    next_id: u32,
}

/// Scene options kept in the file, beyond the picture and timing the project holds itself.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneState {
    /// Written by a version that keeps these: older files open with the usual defaults.
    pub saved: bool,
    pub frame: usize,
    pub col: usize,
    pub onion: bool,
    pub marks: Vec<i32>,
    /// Pinned onion frames.
    pub pinned: Vec<usize>,
    pub onion_opacity: f32,
    /// Opacity chosen for some of the marks.
    pub onion_levels: Vec<(i32, f32)>,
    pub onion_exposed: bool,
    /// Onion skin drawings off their pegs, when the preferences keep them.
    pub pegs: Vec<crate::pegs::Shift>,
    /// Before and after tints; none: the preferences' defaults.
    pub tints: Option<[[u8; 3]; 2]>,
    pub grid: bool,
    pub safe: bool,
    pub light: bool,
    pub camera_view: bool,
    pub fx: bool,
    /// Drawing on a held frame makes a new drawing there (an empty frame always gets one).
    pub create_in_hold: bool,
    /// Brush in use, by name.
    pub brush: Option<String>,
    /// Brush of the eraser.
    pub eraser_brush: Option<String>,
    /// What is outside the camera frame is shown.
    pub outside: bool,
}
impl Default for SceneState {
    fn default() -> Self {
        SceneState { saved: false, frame: 0, col: 0, onion: true, marks: vec![-3, -2, -1, 1, 2], pinned: vec![], onion_opacity: 0.35, onion_levels: vec![], onion_exposed: false, pegs: vec![], tints: None, grid: false, safe: false, light: false, camera_view: true, fx: true, create_in_hold: false, brush: None, eraser_brush: None, outside: true }
    }
}

/// What the colour values of a document mean.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Profile { #[default] Srgb, Linear, DisplayP3, Rec709 }
impl Profile {
    pub const ALL: [Profile; 4] = [Profile::Srgb, Profile::Linear, Profile::DisplayP3, Profile::Rec709];
    pub fn name(self) -> &'static str { match self { Profile::Srgb => "sRGB", Profile::Linear => "Linear sRGB", Profile::DisplayP3 => "Display P3", Profile::Rec709 => "Rec. 709" } }
    pub fn hint(self) -> &'static str {
        match self {
            Profile::Srgb => "Standard for screens and the web.",
            Profile::Linear => "sRGB colors, with layers blended in linear light: softer edges, natural glows and transparency.",
            Profile::DisplayP3 => "Exports are tagged Display P3. The viewer shows the values without converting them.",
            Profile::Rec709 => "Exports are tagged Rec. 709, for video editing and television.",
        }
    }
    /// Primaries and transfer function, as numbered by ITU-T H.273.
    pub fn code(self) -> (u8, u8) { match self { Profile::DisplayP3 => (12, 13), Profile::Rec709 => (1, 1), _ => (1, 13) } }
}

impl Project {
    pub fn new() -> Self {
        let mut p = Project {
            name: "untitled".into(), width: 1920, height: 1080, fps: 24.0, background: [255; 4], range: None,
            levels: BTreeMap::new(), columns: vec![], objects: vec![], camera: 0,
            palette: vec![
                [0, 0, 0, 255], [255, 255, 255, 255], [200, 45, 45, 255], [235, 140, 50, 255], [245, 215, 80, 255],
                [80, 165, 85, 255], [60, 125, 210, 255], [125, 80, 180, 255], [240, 190, 160, 255], [115, 75, 50, 255],
                [140, 140, 140, 255], [60, 60, 70, 255],
            ],
            graph: Graph::new(),
            profile: Profile::Srgb,
            sounds: vec![],
            groups: vec![],
            scene: SceneState::default(),
            next_id: 1,
        };
        p.camera = p.add_object("Camera1".into(), ObjKind::Camera);
        p.add_column(LevelKind::Raster);
        p
    }
    /// Let go of the empty canvas round every drawing worked on since the last time.
    pub fn trim(&mut self) { for d in self.levels.values_mut().flat_map(|l| l.drawings.values_mut()) { d.trim() } }
    fn id(&mut self) -> u32 { self.next_id += 1; self.next_id }
    pub fn add_object(&mut self, name: String, kind: ObjKind) -> u32 {
        let id = self.id();
        self.objects.push(StageObject::new(id, name, kind));
        id
    }
    /// New level + column on top of the stack, with its node.
    pub fn add_column(&mut self, kind: LevelKind) -> usize {
        let n = self.levels.len() + 1;
        let name = format!("{}{n}", match kind { LevelKind::Raster => "Raster", LevelKind::Vector => "Vector", LevelKind::Toonz => "Toonz" });
        let level = self.id();
        self.levels.insert(level, Level { name: name.clone(), kind, drawings: BTreeMap::new(), hooks: BTreeMap::new(), frame: None, palette: vec![INK] });
        let obj = self.add_object(name, ObjKind::Column);
        self.columns.push(Column { obj, level, cells: vec![], loops: vec![], visible: true, locked: false, onion: true, clip: None, group: None });
        self.graph.add_layer(obj);
        self.columns.len() - 1
    }
    /// Styles of a level; one black style when it has none.
    pub fn level_palette(&self, level: u32) -> &[[u8; 4]] {
        self.levels.get(&level).map(|l| &l.palette[..]).filter(|p| !p.is_empty()).unwrap_or(&[INK])
    }
    pub fn column_palette(&self, col: usize) -> &[[u8; 4]] { self.columns.get(col).map_or(&[INK], |c| self.level_palette(c.level)) }
    /// A scene from before levels had their own styles: each level gets a copy of the shared
    /// palette, so every drawing keeps its colours.
    pub fn split_palette(&mut self) {
        let shared = if self.palette.is_empty() { vec![INK] } else { self.palette.clone() };
        for l in self.levels.values_mut() { if l.palette.is_empty() { l.palette = shared.clone() } }
    }
    pub fn add_video(&mut self, name: &str, clip: Clip) -> usize {
        let c = self.add_column(LevelKind::Raster);
        let obj = self.columns[c].obj;
        self.columns[c].clip = Some(clip);
        if let Some(o) = self.object_mut(obj) { o.name = name.into() }
        c
    }
    pub fn add_sound(&mut self, name: &str, path: std::path::PathBuf, start: usize, seconds: f64) {
        let id = self.id();
        self.sounds.push(Sound { id, name: name.into(), path, start, seconds, volume: 1.0, muted: false });
    }
    pub fn remove_column(&mut self, i: usize) {
        let c = self.columns.remove(i);
        self.graph.remove_layer(c.obj);
        self.remove_object(c.obj);
        if !self.columns.iter().any(|o| o.level == c.level) { self.levels.remove(&c.level); }
        for g in &mut self.groups { if g.slot > i { g.slot -= 1 } }
        self.tidy();
    }
    pub fn swap_columns(&mut self, a: usize, b: usize) {
        debug_assert!(self.groups.is_empty(), "groups are reordered with arrange");
        self.graph.swap_layers(self.columns[a].obj, self.columns[b].obj);
        self.columns.swap(a, b);
    }
    pub fn remove_object(&mut self, id: u32) {
        let up = self.object(id).and_then(|o| o.parent);
        self.objects.retain(|o| o.id != id);
        for o in &mut self.objects { if o.parent == Some(id) { o.parent = up } }
    }
    pub fn object(&self, id: u32) -> Option<&StageObject> { self.objects.iter().find(|o| o.id == id) }
    pub fn object_mut(&mut self, id: u32) -> Option<&mut StageObject> { self.objects.iter_mut().find(|o| o.id == id) }
    pub fn name_of(&self, id: u32) -> &str { self.object(id).map_or("?", |o| &o.name) }
    pub fn column_of(&self, obj: u32) -> Option<usize> { self.columns.iter().position(|c| c.obj == obj) }
    pub fn can_parent(&self, child: u32, parent: u32) -> bool {
        let mut p = Some(parent);
        while let Some(i) = p {
            if i == child { return false }
            p = self.object(i).and_then(|o| o.parent);
        }
        true
    }
    /// Everything that moves an object apart from itself: its groups, then its parents.
    pub fn above(&self, id: u32, f: f32) -> Mat {
        let up = self.object(id).and_then(|o| o.parent).map_or(Mat::ID, |p| self.chained(p, f));
        self.grouped(id, f).mul(up)
    }
    fn grouped(&self, id: u32, f: f32) -> Mat { self.around(id).iter().rev().fold(Mat::ID, |m, g| m.mul(self.chained(*g, f))) }
    /// Stage matrix of an object, with the groups it is in.
    pub fn world(&self, id: u32, f: f32) -> Mat {
        if self.groups.is_empty() { self.chained(id, f) } else { self.grouped(id, f).mul(self.chained(id, f)) }
    }
    fn chained(&self, id: u32, f: f32) -> Mat {
        match self.object(id) {
            Some(o) => {
                let l = o.local(f);
                match o.parent {
                    None => l,
                    Some(p) => {
                        let (x, y) = o.parent_hook.and_then(|h| self.hook_offset(p, h, f)).unwrap_or((0.0, 0.0));
                        self.chained(p, f).mul(Mat::translate(x, y)).mul(l)
                    }
                }
            }
            None => Mat::ID,
        }
    }
    /// How far a hook has moved since the first drawing that carries it.
    fn hook_offset(&self, obj: u32, hook: u32, f: f32) -> Option<(f32, f32)> {
        let c = &self.columns[self.column_of(obj)?];
        let h = self.levels.get(&c.level)?.hooks.get(&hook)?;
        let now = h.get(&c.cell(f.max(0.0) as usize)?)?;
        let first = h.values().next()?;
        Some((now[0] - first[0], now[1] - first[1]))
    }
    pub fn opacity(&self, id: u32, f: f32) -> f32 {
        // A layer follows its parent's movement only; a peg's opacity carries down.
        let up = |p: u32| if self.object(p).is_some_and(|q| q.kind == ObjKind::Peg) { self.opacity(p, f) } else { 1.0 };
        self.object(id).map_or(1.0, |o| o.channels[OPACITY].eval(f) / 100.0 * o.parent.map_or(1.0, up))
    }
    pub fn len(&self) -> usize {
        let drawn = self.columns.iter().map(|c| c.clip.as_ref().map_or(c.len(), |v| v.start + v.len(self.fps)));
        drawn.chain(self.sounds.iter().map(|s| s.start + s.len(self.fps))).max().unwrap_or(0).max(1)
    }
    pub fn play_range(&self) -> (usize, usize) {
        match self.range { Some((a, b)) if a <= b => (a, b), _ => (0, self.len() - 1) }
    }
    pub fn drawing(&self, col: usize, frame: usize) -> Option<&Drawing> {
        let c = self.columns.get(col)?;
        self.levels.get(&c.level)?.drawings.get(&c.cell(frame)?)
    }
    pub fn drawing_mut(&mut self, col: usize, frame: usize) -> Option<&mut Drawing> {
        let c = self.columns.get(col)?;
        let n = c.cell(frame)?;
        self.levels.get_mut(&c.level)?.drawings.get_mut(&n)
    }
    /// Put a blank drawing in the cell (or the source cell of a virtual frame).
    pub fn new_drawing(&mut self, col: usize, frame: usize) -> Option<u32> {
        let (w, h) = (self.width, self.height);
        let c = self.columns.get_mut(col).filter(|c| c.clip.is_none())?;
        let lvl = self.levels.get_mut(&c.level)?;
        let [w, h] = lvl.frame.unwrap_or([w, h]);
        let n = lvl.add_blank(w, h);
        c.set(c.slot(frame).stored(), Some(n));
        Some(n)
    }
    /// Drawing under the playhead, created on demand. Virtual frames resolve to their source.
    /// Drop the values tried without a key, but those at the frame `keep`. Returns how many.
    pub fn let_go(&mut self, keep: Option<f32>) -> usize {
        let all = self.objects.iter_mut().flat_map(|o| &mut o.channels).chain(self.graph.nodes.iter_mut().flat_map(|n| &mut n.params));
        all.filter(|c| c.held.is_some_and(|h| Some(h.0) != keep)).map(|c| c.held = None).count()
    }
    pub fn ensure_drawing(&mut self, col: usize, frame: usize, create_in_hold: bool) -> Option<&mut Drawing> {
        let c = self.columns.get(col).filter(|c| c.clip.is_none())?;
        let exists = c.cell(frame).is_some_and(|n| self.levels[&c.level].drawings.contains_key(&n));
        let held = exists && c.raw(frame).is_none_or(|n| n == STOP);
        if !exists || (held && create_in_hold) { self.new_drawing(col, frame); }
        self.drawing_mut(col, frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parenting() {
        let mut p = Project::new();
        let peg = p.add_object("Peg1".into(), ObjKind::Peg);
        let col = p.columns[0].obj;
        p.object_mut(col).unwrap().parent = Some(peg);
        assert!(!p.can_parent(peg, col));
        let o = p.object_mut(peg).unwrap();
        o.channels[ROT].default = 90.0;
        o.channels[POS_X].default = 10.0;
        let (x, y) = p.world(col, 0.0).apply(5.0, 0.0);
        assert!((x - 10.0).abs() < 1e-3 && (y - 5.0).abs() < 1e-3);
        let (x, y) = p.world(col, 0.0).inverse().apply(x, y);
        assert!((x - 5.0).abs() < 1e-3 && y.abs() < 1e-3);
    }
    #[test]
    fn held_frames_edit_or_create() {
        let mut p = Project::new();
        p.width = 4;
        p.height = 4;
        let a = p.ensure_drawing(0, 0, false).unwrap().uid();
        assert_eq!(p.ensure_drawing(0, 3, false).unwrap().uid(), a);
        assert_ne!(p.ensure_drawing(0, 3, true).unwrap().uid(), a);
        assert_eq!(p.columns[0].cell(2), Some(1));
        assert_eq!(p.columns[0].cell(3), Some(2));
    }
}

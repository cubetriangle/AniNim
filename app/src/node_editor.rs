//! Node compositor canvas.
use crate::app::Studio;
use crate::node_layout::{Frame, Port, Shown, BAR};
use crate::node_fx::{Graph, Kind, Link, Node, Sock, CATEGORIES};
use crate::icon_data as ic;
use crate::icons;
use crate::render;
use crate::theme;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, Modifiers, PointerButton, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use std::collections::HashMap;

pub const W: f32 = 196.0;
pub const HEAD: f32 = 32.0;
pub const ROW: f32 = 25.0;
const PREVIEW: f32 = 112.0;

enum Drag {
    Pan,
    /// Ctrl + middle drag: zoom about this point of the graph.
    Zoom(Pos2),
    Box(Pos2),
    /// Nodes being moved; a shift click on a selected node drops it from the selection unless it moves.
    /// The node held, and with the grid how far the pointer is ahead of it.
    Move { toggle: Option<u32>, moved: f32, held: u32, ahead: Vec2 },
    /// A corner of the frame of a group: its left, its top, where it was taken, and the room then.
    Size { group: u32, left: bool, top: bool, from: Pos2, was: [f32; 4] },
    /// A row of a merge, towards another place in it.
    Slot { merge: u32, slot: usize, from: Pos2, moved: bool },
    /// From an output, towards an input.
    Link { from: u32, out: usize },
    /// From a free input, towards an output.
    Back { to: u32, input: usize },
    /// Alt + drag on the canvas: a line through the screen that cuts the links it crosses.
    Cut(Vec<Pos2>),
}

/// Nodes gliding to new places: when all are arranged, or when a group folds or unfolds.
struct Glide {
    /// From 0 to 1.
    t: f32, time: f32,
    /// Where the nodes, and the view, come from.
    from: HashMap<u32, [f32; 2]>,
    view: (Vec2, f32),
    fold: Option<Folding>,
}
struct Folding {
    id: u32,
    open: bool,
    /// How unfolded it was, from 0 to 1, and its place then: its frame and the dot of its picture.
    was: (f32, Rect, Pos2),
    to: (Rect, Pos2),
    /// What is in it, where it is when unfolded.
    inside: HashMap<u32, [f32; 2]>,
}
/// What a glide shows at one moment. The nodes are lent their places on the way; `real` gives
/// them back.
struct Pose { real: Vec<(u32, [f32; 2], bool)>, fold: Option<(u32, f32, Rect, Pos2)> }
impl Pose {
    fn shown(&self, g: &Graph) -> Shown { g.shown_as(self.fold.map(|f| (f.0, f.2, f.3))) }
    fn give_back(self, g: &mut Graph) { for (id, pos, open) in self.real { if let Some(n) = g.node_mut(id) { (n.pos, n.open) = (pos, open) } } }
    /// Ends of a link. One that leaves a group on its way slides between its dot on the folded
    /// group and the node it belongs to.
    fn ends(&self, g: &Graph, s: &Shown, l: &Link) -> Option<(Pos2, Pos2)> {
        let (a, b) = link_ends(g, s, l)?;
        let Some((id, k, r, _)) = self.fold.filter(|f| f.0 != l.to) else { return Some((a, b)) };
        let (from, to) = (self.part(s, l.from).is_some(), self.part(s, l.to).is_some());
        if from == to { return Some((a, b)) }
        let port = Port { node: if from { l.from } else { l.to }, socket: if from { l.out } else { l.input }, out: from };
        let Some(i) = g.ports(id).iter().position(|p| *p == port) else { return Some((a, b)) };
        let dot = port_y(i) + r.min.y;
        Some(if from { (pos2(r.max.x, dot).lerp(a, k), b) } else { (a, pos2(r.min.x, dot).lerp(b, k)) })
    }
    /// How visible a node or a link end is, in a group on its way: None for what is not in it.
    fn part(&self, s: &Shown, id: u32) -> Option<(f32, Rect)> { let f = self.fold?; s.frame(f.0)?.inside.contains(&id).then_some((f.1, f.2)) }
}
/// Seconds a glide lasts.
const GLIDE: f32 = 0.13;
fn ease(t: f32) -> f32 { let u = 1.0 - t.clamp(0.0, 1.0); 1.0 - u * u * u }
fn mid(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] { [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t] }
fn pose(st: &mut Studio) -> Pose {
    let mut p = Pose { real: vec![], fold: None };
    let Some(a) = &st.nodes.glide else { return p };
    let t = ease(a.t);
    for n in &mut st.project.graph.nodes {
        let inside = a.fold.as_ref().and_then(|f| f.inside.get(&n.id));
        let pos = match (inside, a.from.get(&n.id)) { (Some(i), _) => *i, (_, Some(f)) => mid(*f, n.pos, t), _ => n.pos };
        p.real.push((n.id, n.pos, n.open));
        n.pos = pos;
        if let Some(f) = a.fold.as_ref().filter(|f| f.id == n.id) {
            n.open = true;
            p.fold = Some((n.id, f.was.0 + (f.open as u8 as f32 - f.was.0) * t, Rect::from_min_max(f.was.1.min.lerp(f.to.0.min, t), f.was.1.max.lerp(f.to.0.max, t)), f.was.2.lerp(f.to.1, t)));
        }
    }
    p
}
/// Change the places of nodes, which glide there from where they are seen.
fn glide(st: &mut Studio, folded: Option<u32>, change: impl FnOnce(&mut Studio)) {
    let look = |g: &Graph, s: &Shown, id: u32| Some((s.rect(g, id)?, s.out_pos(g, id, 0)?));
    let is_open = |st: &Studio, id: u32| st.project.graph.node(id).is_some_and(|n| n.open);
    let places = |g: &Graph| g.nodes.iter().map(|n| (n.id, n.pos)).collect::<HashMap<_, _>>();
    let view = st.nodes.seen_view();
    let now = pose(st);
    let g = &st.project.graph;
    let (from, s) = (places(g), now.shown(g));
    let was = folded.and_then(|id| { let (r, o) = look(g, &s, id)?; Some((now.fold.filter(|f| f.0 == id).map(|f| f.1), r, o)) });
    now.give_back(&mut st.project.graph);
    let before = (places(&st.project.graph), folded.is_some_and(|id| is_open(st, id)));
    change(st);
    let g = &st.project.graph;
    let fold = folded.and_then(|id| {
        let (k, r, o) = was?;
        let open = is_open(st, id);
        let unfolded = if open { places(g) } else { before.0 };
        let inside = g.inside(id).into_iter().filter_map(|i| Some((i, *unfolded.get(&i)?))).collect();
        Some(Folding { id, open, was: (k.unwrap_or(before.1 as u8 as f32), r, o), to: look(g, &g.shown(), id)?, inside })
    });
    st.nodes.glide = Some(Glide { t: 0.0, time: GLIDE, from, view, fold });
}
/// Frame every node, the view gliding there.
fn frame_all(st: &mut Studio) {
    glide(st, None, |_| {});
    if let Some(a) = &mut st.nodes.glide { a.time = 0.24 }
    st.nodes.home = true;
}
/// The middle of a square of the grid is this far from the next.
const GRID: f32 = 28.0;

pub struct NodeEd {
    /// A finger or a pen on the screen, not the mouse.
    touch: bool,
    /// Where the middle of the graph is on the screen, for tests.
    #[cfg(test)]
    middle: Pos2,
    pub pan: Vec2,
    pub zoom: f32,
    pub sel: Vec<u32>,
    drag: Option<Drag>,
    /// Add-node menu: screen position and search text.
    menu: Option<Pos2>,
    search: String,
    focus: bool,
    home: bool,
    thumbs: HashMap<u32, egui::TextureHandle>,
    thumb_key: (Option<std::sync::Arc<crate::model::Project>>, usize),
    thumb_gen: u64,
    /// Where the last right click landed, and a link to splice the next added node into.
    at: Option<Pos2>,
    splice: Option<crate::node_fx::Link>,
    customize: bool,
    /// Layers selected when their nodes were last selected with them, and a layer selected since,
    /// be it the same one.
    seen: Option<(u32, Vec<u32>)>,
    pub ask: bool,
    glide: Option<Glide>,
    /// The finished picture beside the nodes: how much larger than its frame, and the point of it
    /// in the middle, from 0 to 1.
    pub close: (f32, Pos2),
}
impl Default for NodeEd {
    fn default() -> Self {
        Self {
            #[cfg(test)]
            middle: Pos2::ZERO,
            touch: false, pan: Vec2::ZERO, zoom: 1.0, sel: vec![], drag: None, menu: None, search: String::new(), focus: false, home: true,
            thumbs: HashMap::new(), thumb_key: (None, 0), thumb_gen: 0, at: None, splice: None, customize: false, seen: None, ask: false, glide: None, close: (1.0, pos2(0.5, 0.5)),
        }
    }
}
impl NodeEd {
    pub fn busy(&self) -> bool { self.drag.is_some() }
    #[cfg(test)]
    pub fn customizing(&self) -> bool { self.customize }
    /// The view on its way, while the nodes glide.
    fn seen_view(&self) -> (Vec2, f32) {
        let Some(a) = &self.glide else { return (self.pan, self.zoom) };
        let t = ease(a.t);
        (a.view.0 + (self.pan - a.view.0) * t, a.view.1 + (self.zoom - a.view.1) * t)
    }
    /// Frame every node on the next draw.
    pub fn home(&mut self) { self.home = true }
}

fn sock_color(s: Sock) -> Color32 {
    match s {
        Sock::Image => Color32::from_rgb(0xc7, 0xc7, 0x29),
        Sock::Mask => Color32::from_rgb(0xa1, 0xa1, 0xa1),
        Sock::Value => Color32::from_rgb(0x5f, 0xb8, 0x6b),
    }
}
fn cat_color(cat: &str) -> Color32 {
    match CATEGORIES.iter().position(|c| *c == cat) {
        Some(0) => Color32::from_rgb(0x7d, 0x3a, 0x44),
        Some(1) => Color32::from_rgb(0x7a, 0x6a, 0x2c),
        Some(2) => Color32::from_rgb(0x4a, 0x3f, 0x7c),
        Some(3) => Color32::from_rgb(0x2e, 0x68, 0x68),
        Some(4) => Color32::from_rgb(0x5c, 0x5c, 0x5c),
        Some(5) => Color32::from_rgb(0x3a, 0x66, 0x3e),
        Some(7) => Color32::from_rgb(0x7a, 0x48, 0x28),
        _ => Color32::from_rgb(0x2f, 0x4f, 0x80),
    }
}

/// Canvas-space layout shared by drawing and hit testing.
fn rows(g: &Graph, n: &Node) -> usize { n.kind.spec().outputs.len() + has_mode(n.kind) as usize + inputs(g, n) + n.params.len() + if n.kind == Kind::Group { g.ports(n.id).len() } else { 0 } }
/// Image and mask inputs. A merge has one per picture, and always a free one under them.
/// What feeds a group is inside it.
fn inputs(g: &Graph, n: &Node) -> usize { match n.kind { Kind::Merge => g.slots(n.id) + 1, Kind::Group => 0, k => k.spec().inputs.len() } }
/// Nodes with a blend mode to choose.
fn has_mode(k: Kind) -> bool { matches!(k, Kind::Layer | Kind::Group | Kind::Blend) }
pub fn size(g: &Graph, n: &Node) -> Vec2 { vec2(W, HEAD + rows(g, n) as f32 * ROW + 10.0 + if n.preview { PREVIEW } else { 0.0 }) }
pub fn out_pos(n: &Node, i: usize) -> Pos2 { pos2(n.pos[0] + W, n.pos[1] + HEAD + (i as f32 + 0.5) * ROW) }
/// On a folded group, a socket of a node in it, under its own rows.
pub fn port_pos(n: &Node, i: usize, out: bool) -> Pos2 { pos2(n.pos[0] + if out { W } else { 0.0 }, n.pos[1] + port_y(i)) }
fn port_y(i: usize) -> f32 { HEAD + (i as f32 + 2.5) * ROW }
/// The rows of a merge are in the order of the timeline: its last slot, the topmost layer, comes first.
pub fn in_pos(g: &Graph, n: &Node, i: usize) -> Pos2 {
    let i = if n.kind == Kind::Merge { g.slots(n.id).checked_sub(i + 1).unwrap_or(i) } else { i };
    let r = n.kind.spec().outputs.len() + has_mode(n.kind) as usize + i;
    pos2(n.pos[0], n.pos[1] + HEAD + (r as f32 + 0.5) * ROW)
}

#[derive(Clone, Copy)]
struct Map { c: Pos2, pan: Vec2, z: f32 }
impl Map {
    fn s(&self, p: Pos2) -> Pos2 { self.c + self.pan + p.to_vec2() * self.z }
    fn g(&self, p: Pos2) -> Pos2 { ((p - self.c - self.pan) / self.z).to_pos2() }
}

fn noodle(p: &egui::Painter, a: Pos2, b: Pos2, c: Color32, w: f32, z: f32) {
    let k = ((b.x - a.x).abs() * 0.5).max(30.0 * z);
    let pts = [a, a + vec2(k, 0.0), b - vec2(k, 0.0), b];
    for (w, c) in [(w + 2.0, Color32::from_black_alpha(140)), (w, c)] {
        p.add(egui::epaint::CubicBezierShape::from_points_stroke(pts, false, Color32::TRANSPARENT, Stroke::new(w, c)));
    }
}
/// Points along a noodle, in graph space.
fn noodle_points(a: Pos2, b: Pos2) -> Vec<Pos2> {
    let k = ((b.x - a.x).abs() * 0.5).max(30.0);
    let at = |t: f32| {
        let u = 1.0 - t;
        let (c, d) = (a + vec2(k, 0.0), b - vec2(k, 0.0));
        (a.to_vec2() * u * u * u + c.to_vec2() * 3.0 * u * u * t + d.to_vec2() * 3.0 * u * t * t + b.to_vec2() * t * t * t).to_pos2()
    };
    (0..=32).map(|i| at(i as f32 / 32.0)).collect()
}
fn noodle_distance(a: Pos2, b: Pos2, q: Pos2) -> f32 { noodle_points(a, b).iter().map(|p| p.distance(q)).fold(f32::MAX, f32::min) }
/// Ends of a link, in graph space, on the node of a folded group for what is in it; None when
/// all of it is in there.
fn link_ends(g: &Graph, s: &Shown, l: &Link) -> Option<(Pos2, Pos2)> {
    if s.holder(l.from).is_some_and(|h| h == l.to || s.holder(l.to) == Some(h)) { return None }
    Some((s.out_end(g, l.from, l.out)?, s.in_end(g, l.to, l.input)?))
}
/// Segments `a b` and `c d` cross.
fn crosses(a: Pos2, b: Pos2, c: Pos2, d: Pos2) -> bool {
    let side = |p: Pos2, q: Pos2, r: Pos2| (q - p).x * (r - p).y - (q - p).y * (r - p).x;
    let (d1, d2, d3, d4) = (side(c, d, a), side(c, d, b), side(a, b, c), side(a, b, d));
    (d1 > 0.0) != (d2 > 0.0) && (d3 > 0.0) != (d4 > 0.0)
}
/// Links crossed by a line drawn through the graph.
fn cut_links(st: &Studio, line: &[Pos2]) -> Vec<Link> {
    let s = st.project.graph.shown();
    st.project.graph.links.iter().copied().filter(|l| {
        let Some((a, b)) = link_ends(&st.project.graph, &s, l) else { return false };
        let n = noodle_points(a, b);
        n.windows(2).any(|s| line.windows(2).any(|c| crosses(s[0], s[1], c[0], c[1])))
    }).collect()
}
fn hit_link(st: &Studio, q: Pos2, skip: Option<u32>) -> Option<Link> {
    let (g, s) = (&st.project.graph, st.project.graph.shown());
    g.links.iter().copied().filter(|l| Some(l.from) != skip && Some(l.to) != skip).find(|l| link_ends(g, &s, l).is_some_and(|(a, b)| noodle_distance(a, b, q) < 14.0))
}

/// Buttons of the compositor bar.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum NodeTool { Add, Preview, Delete, Frame, Duplicate, Mute, Disconnect, SelectAll, Arrange, Grid }
impl NodeTool {
    pub const ALL: [NodeTool; 10] = [NodeTool::Add, NodeTool::Preview, NodeTool::Delete, NodeTool::Frame, NodeTool::Duplicate, NodeTool::Mute, NodeTool::Disconnect, NodeTool::SelectAll, NodeTool::Arrange, NodeTool::Grid];
    pub fn defaults() -> Vec<(NodeTool, bool)> { Self::ALL.iter().map(|t| (*t, matches!(t, NodeTool::Add | NodeTool::Preview | NodeTool::Delete | NodeTool::Frame | NodeTool::Arrange | NodeTool::Grid))).collect() }
    pub fn info(self) -> (&'static icons::Icon, &'static str) {
        match self {
            NodeTool::Add => (&ic::ADD, "Add a node  (Shift A)"), NodeTool::Preview => (&ic::HIDE_OFF, "Preview on the node  (P)"),
            NodeTool::Delete => (&ic::TRASH, "Delete  (X)"), NodeTool::Frame => (&ic::ZOOM_ALL, "Frame all  (Home)"),
            NodeTool::Duplicate => (&ic::DUPLICATE, "Duplicate  (Shift D)"), NodeTool::Mute => (&ic::MUTE_IPO_ON, "Mute  (M)"),
            NodeTool::Disconnect => (&ic::UNLINKED, "Disconnect"), NodeTool::SelectAll => (&ic::SELECT_EXTEND, "Select all  (A)"),
            NodeTool::Arrange => (&ic::NODETREE, "Arrange the nodes"), NodeTool::Grid => (&ic::GRID, "Grid: nodes moved snap to it"),
        }
    }
    fn run(self, st: &mut Studio, at: Pos2) {
        match self {
            NodeTool::Add => open_menu(st, at), NodeTool::Preview => preview(st), NodeTool::Delete => delete(st), NodeTool::Frame => frame_all(st),
            NodeTool::Duplicate => duplicate(st), NodeTool::Mute => mute(st),
            NodeTool::Disconnect => disconnect(st),
            NodeTool::SelectAll => select_all(st),
            NodeTool::Arrange => arrange(st),
            NodeTool::Grid => st.prefs.node_grid = !st.prefs.node_grid,
        }
    }
}
fn select_all(st: &mut Studio) { let s = st.project.graph.shown(); st.nodes.sel = st.project.graph.nodes.iter().map(|n| n.id).filter(|n| !s.hidden.contains(n)).collect() }
/// Every node back in its place, as before any was moved by hand.
fn arrange(st: &mut Studio) { glide(st, None, |st| { st.project.graph.manual = false; st.project.graph.tidy_nodes(); }); st.nodes.home = true }
/// Fold or unfold a group.
fn fold(st: &mut Studio, id: u32) {
    let open = !st.project.graph.node(id).is_some_and(|n| n.open);
    glide(st, Some(id), |st| st.project.graph.fold(id, open));
    st.nodes.sel = vec![id];
    select_owner(st, id);
}
/// A link made by hand, or a slot of a merge moved: the timeline takes the order of the merges.
fn link(st: &mut Studio, from: u32, out: usize, to: u32, input: usize) -> bool {
    let g = &mut st.project.graph;
    // Dropped on a row of a merge, it takes the place of that row, which goes down.
    let input = if g.node(to).is_some_and(|n| n.kind == Kind::Merge) && input < g.slots(to) { input + 1 - g.slot_links(to).iter().any(|l| l.input <= input && (l.from, l.out) == (from, out)) as usize } else { input };
    let done = g.wire(from, out, to, input);
    if done { crate::timeline::keep_active(st, |p| p.follow_graph()) }
    done
}
/// Where a row of a merge would go, dropped at `q`: the gap it goes in, from the top.
fn gap(g: &Graph, merge: u32, q: Pos2) -> Option<usize> { let n = g.node(merge)?; Some((((q.y - n.pos[1] - HEAD) / ROW - 1.0).round().max(0.0) as usize).min(g.slots(merge))) }
fn move_slot(st: &mut Studio, merge: u32, slot: usize, gap: usize) {
    let n = st.project.graph.slots(merge);
    let at = n.saturating_sub(gap);
    let to = if slot < at { at - 1 } else { at };
    if to == slot || slot >= n { return }
    st.project.graph.move_slot(merge, slot, to);
    crate::timeline::keep_active(st, |p| p.follow_graph());
}
/// Width the bar needs for the buttons shown.
pub fn header_width(st: &Studio) -> f32 {
    let n = st.prefs.node_tools.iter().filter(|t| t.1 && t.0 != NodeTool::Grid).count();
    let add = st.prefs.node_tools.iter().any(|t| t.1 && t.0 == NodeTool::Add);
    (n as f32 * 29.0 + if add { 34.0 } else { 0.0 } + 16.0).max(48.0)
}
/// The grid has a small bar of its own, beside that of the other tools.
pub fn grid_shown(st: &Studio) -> bool { st.prefs.node_tools.iter().any(|t| *t == (NodeTool::Grid, true)) }
pub fn grid_button(ui: &mut Ui, st: &mut Studio) {
    let (icon, tip) = NodeTool::Grid.info();
    if icons::toggle(ui, &mut st.prefs.node_grid, icon, &format!("{tip}\nRight-click to choose the tools shown")).secondary_clicked() { st.nodes.customize = true }
}
/// The compositor bar. Buttons can be dragged onto each other to reorder them; right-click
/// chooses which ones are shown.
pub fn header(ui: &mut Ui, st: &mut Studio) {
    let mut moved = None;
    for (t, on) in st.prefs.node_tools.clone() {
        if !on || t == NodeTool::Grid { continue }
        let (icon, tip) = t.info();
        let r = if t == NodeTool::Add { ui.add(icons::button(ui, icon, "Add").sense(egui::Sense::click_and_drag())) } else { icons::btn(ui, icon, tip) };
        let r = r.interact(egui::Sense::click_and_drag()).on_hover_text(format!("{tip}\nDrag to reorder, right-click to choose the tools shown"));
        if r.clicked() { t.run(st, r.rect.left_bottom() + vec2(60.0, 40.0)) }
        r.dnd_set_drag_payload(t);
        if r.dnd_hover_payload::<NodeTool>().is_some_and(|x| *x != t) { ui.painter().vline(r.rect.min.x - 1.5, r.rect.y_range(), Stroke::new(2.0_f32, theme::select())); }
        if let Some(x) = r.dnd_release_payload::<NodeTool>() { moved = Some((*x, t)) }
    }
    if let Some((a, b)) = moved.filter(|m| m.0 != m.1) {
        let l = &mut st.prefs.node_tools;
        if let Some(i) = l.iter().position(|x| x.0 == a) { let item = l.remove(i); let j = l.iter().position(|x| x.0 == b).unwrap_or(l.len()); l.insert(j, item) }
    }
    let area = ui.clip_rect();
    if ui.rect_contains_pointer(area) && ui.input(|i| i.pointer.secondary_clicked()) { st.nodes.customize = true }
    let id = ui.id().with("node tools");
    if st.nodes.customize {
        let mut open = true;
        crate::widgets::by_top(ui.ctx(), id, None);
        egui::Window::new("Compositor tools").id(id).order(egui::Order::Foreground).open(&mut open).collapsible(false).resizable(false).default_pos(area.left_bottom() + vec2(0.0, 8.0)).show(ui.ctx(), |ui| {
            ui.weak("Tick to show. Drag the buttons on the bar to reorder them.");
            for (t, on) in &mut st.prefs.node_tools {
                let (icon, tip) = t.info();
                ui.horizontal(|ui| { crate::widgets::check(ui, on, ""); icons::inline(ui, icon); ui.label(tip.split("  ").next().unwrap_or(tip)); });
            }
            if icons::labeled(ui, &ic::LOOP_BACK, "Reset").clicked() { st.prefs.node_tools = NodeTool::defaults() }
        });
        if !open { st.nodes.customize = false }
    }
}
pub fn side(ui: &mut Ui, st: &mut Studio) {
    let (f, auto) = (st.frame as f32, st.prefs.auto_key);
    let Some(n) = st.nodes.sel.last().copied().and_then(|n| st.project.graph.node(n)) else { ui.weak("Select a node in FX Nodes"); return };
    let (id, kind, obj) = (n.id, n.kind, n.obj);
    crate::widgets::section(ui, kind.icon(), kind.spec().name, |ui| {
        if matches!(kind, Kind::Layer | Kind::Group) {
            ui.horizontal(|ui| { ui.label("Blend mode"); crate::timeline::blend_combo(ui, st, obj, 120.0) });
        }
        let Some(n) = st.project.graph.node_mut(id) else { return };
        ui.horizontal(|ui| {
            crate::widgets::check(ui, &mut n.muted, "Muted");
            crate::widgets::check(ui, &mut n.preview, "Preview");
        });
        if let Some((bad, t)) = n.kind.note() { ui.add(egui::Label::new(egui::RichText::new(t).size(11.5).color(if bad { theme::tone(Color32::from_rgb(0xf0, 0x80, 0x70)) } else { theme::soft() })).wrap()); }
        if n.params.is_empty() { return }
        crate::widgets::sub(ui, "Parameters", |ui| for c in &mut n.params { crate::timeline::channel_row(ui, c, f, auto) });
    });
}

pub fn ui(ui: &mut Ui, st: &mut Studio) {
    let (rect, resp) = ui.allocate_exact_size(ui.available_size().max(vec2(20.0, 20.0)), Sense::click_and_drag());
    let i = st.insets;
    // Frame inside what the floating panels leave free.
    let open = Rect::from_min_max(rect.min + vec2(i[0], i[1]), rect.max - vec2(i[2], i[3]));
    if st.nodes.home { home(st, open); st.nodes.home = false }
    if let Some(a) = &mut st.nodes.glide {
        // A slow frame does not skip the way.
        a.t += ui.input(|i| i.stable_dt).min(0.05) / a.time;
        // Undone meanwhile, or done.
        let lost = a.fold.as_ref().is_some_and(|f| st.project.graph.node(f.id).is_none_or(|n| n.open != f.open));
        if a.t >= 1.0 || lost { st.nodes.glide = None } else { ui.ctx().request_repaint() }
    }
    let (pan, z) = st.nodes.seen_view();
    let m = Map { c: open.center(), pan, z };
    #[cfg(test)]
    { st.nodes.middle = m.c; }
    let p = ui.painter_at(rect);
    p.rect_filled(rect, if i == [0.0; 4] { 12.0 } else { 0.0 }, theme::canvas());
    grid(&p, rect, m);
    thumbnails(ui.ctx(), st);
    let pointer = ui.input(|i| i.pointer.latest_pos()).unwrap_or(rect.center());
    let q = m.g(pointer);
    st.nodes.touch = ui.input(|i| i.any_touches());
    let way = pose(st);
    let shown = way.shown(&st.project.graph);
    for f in &shown.frames {
        let k = way.fold.filter(|x| x.0 == f.group).map_or(1.0, |x| x.1);
        let (p, _) = part(&p, &way, &shown, f.group, m, rect);
        let r = Rect::from_min_max(m.s(f.rect.min), m.s(f.rect.max));
        let on = st.nodes.sel.contains(&f.group);
        let ink = calm(crate::timeline::group_ink());
        let round = 16.0 * m.z.min(1.2);
        // Nearly folded, it is as plain as the node it becomes.
        if k < 1.0 { p.rect_filled(r, round, theme::card().gamma_multiply(1.0 - k)); }
        p.rect(r, round, ink.gamma_multiply(0.07), Stroke::new(if on { 2.0 } else { 1.3_f32 }, if on { theme::select() } else { ink.gamma_multiply(0.5) }));
    }
    // links
    let g = &st.project.graph;
    let drop = match st.nodes.drag {
        Some(Drag::Move { .. }) if ui.input(|i| i.modifiers.shift) => snap_link(st),
        _ => None,
    };
    let mut riding: Vec<(Pos2, Color32)> = vec![];
    for l in &g.links {
        let (Some(a), Some(b)) = (g.node(l.from), g.node(l.to)) else { continue };
        // The link the node will be dropped into fades: the preview below shows the new wiring.
        let col = if drop == Some(*l) { sock_color(Sock::Image).gamma_multiply(0.25) } else if a.muted || b.muted { Color32::from_rgb(0x9a, 0x3a, 0x3a) } else { sock_color(g.out_type(l.from, l.out).unwrap_or(Sock::Image)) };
        if let Some((x, y)) = way.ends(g, &shown, l) {
            // Links in a group that unfolds appear with it; those that leave it are whole.
            let inner = [l.from, l.to].into_iter().find(|i| way.part(&shown, *i).is_some());
            let crosses = l.to != way.fold.map_or(0, |f| f.0) && [l.from, l.to].iter().any(|i| way.part(&shown, *i).is_none());
            let p = if crosses { p.clone() } else { part(&p, &way, &shown, inner.unwrap_or(l.from), m, rect).0 };
            noodle(&p, m.s(x), m.s(y), col, 1.8 * m.z.max(0.35), m.z);
            // The dot it has on the folded group goes along, over the nodes, until it reaches its own.
            if crosses { if let Some((k, _)) = inner.and_then(|i| way.part(&shown, i)) { riding.push((if inner == Some(l.from) { x } else { y }, col.gamma_multiply(1.0 - k))) } }
        }
    }
    // Shift held over a link: how the node will sit in it, in the selection colour.
    if let (Some(l), [id]) = (drop, &st.nodes.sel[..]) {
        if let (Some((i, o)), Some((a, b)), Some(n)) = (g.splice_ports(*id, l), link_ends(g, &shown, &l), g.node(*id)) {
            let w = 2.4 * m.z.max(0.6);
            noodle(&p, m.s(a), m.s(in_pos(g, n, i)), theme::select(), w, m.z);
            noodle(&p, m.s(out_pos(n, o)), m.s(b), theme::select(), w, m.z);
        }
    }
    match &st.nodes.drag {
        Some(Drag::Link { from, out }) => if let Some(a) = shown.out_end(g, *from, *out).or_else(|| shown.out_pos(g, shown.holder(*from)?, 0)) { noodle(&p, m.s(a), pointer, theme::select(), 1.8, m.z) },
        Some(Drag::Back { to, input }) => if let Some(b) = shown.in_end(g, *to, *input) { noodle(&p, pointer, m.s(b), theme::select(), 1.8, m.z) },
        _ => {}
    }
    way.give_back(&mut st.project.graph);
    interact(ui, st, &resp, m, pointer, q);
    // A right click picks what is under it, so the menu acts on that.
    if resp.secondary_clicked() || (resp.hovered() && ui.input(|i| i.pointer.secondary_pressed())) {
        st.nodes.at = Some(q);
        if let Hit::Node(id) | Hit::Fold(id) | Hit::Slot(id, _) = hit(st, q, m.z) { if !st.nodes.sel.contains(&id) { st.nodes.sel = vec![id]; select_owner(st, id) } } else { st.nodes.sel.clear() }
    }
    resp.context_menu(|ui| node_menu(ui, st, pointer));
    let way = pose(st);
    let shown = way.shown(&st.project.graph);
    for f in &shown.frames {
        let k = way.fold.filter(|x| x.0 == f.group).map_or(1.0, |x| x.1);
        let (p, clip) = part(&p, &way, &shown, f.group, m, rect);
        frame_bar(ui, st, &p, m, f, k, clip)
    }
    let ids: Vec<u32> = st.project.graph.nodes.iter().map(|n| n.id).filter(|n| !shown.hidden.contains(n) && shown.frame(*n).is_none()).collect();
    for id in ids {
        let (p, clip) = part(&p, &way, &shown, id, m, rect);
        let seen = way.part(&shown, id).map_or(1.0, |x| x.0);
        ui.scope(|ui| { ui.multiply_opacity(seen); draw(ui, st, &p, m, id, &shown, clip) });
    }
    way.give_back(&mut st.project.graph);
    for (q, c) in riding { p.circle_filled(m.s(q), socket(m.z), c); }
    // What is drawn with the pointer goes over the nodes.
    match &st.nodes.drag {
        Some(Drag::Cut(pts)) => {
            let s = Stroke::new(2.0_f32, Color32::from_rgb(0xe0, 0x50, 0x50));
            for w in pts.windows(2) { p.extend(egui::Shape::dashed_line(&[w[0], w[1]], s, 6.0, 4.0)); }
        }
        Some(Drag::Box(a)) => { p.rect(Rect::from_two_pos(*a, pointer), 4.0, theme::wash(32), Stroke::new(1.0_f32, theme::accent())); }
        _ => {}
    }
    add_menu(ui, st, m, rect);
}

/// The dots of the grid, smaller from farther away. Too close together, every other one fades out
/// until it is gone.
fn grid(p: &egui::Painter, r: Rect, m: Map) {
    if !(m.z > 0.01) || !m.z.is_finite() { return }
    const CLOSE: f32 = 14.0;
    let mut step = GRID * m.z;
    while step < CLOSE { step *= 2.0 }
    let ink = theme::dot();
    let radius = 1.8 * m.z.clamp(0.3, 1.6);
    // Fully there from half as far again; under that, those of the wider grid stay.
    let near = ((step / CLOSE - 1.0) / 0.5).clamp(0.0, 1.0);
    let o = m.s(Pos2::ZERO).to_vec2();
    if near < 1.0 { crate::widgets::dots_of(p, r, o, step * 2.0, radius, ink); }
    crate::widgets::dots_of(p, r, o, step, radius, ink.gamma_multiply(near));
}
/// Where to paint a node, and what of it: in a group on its way, inside its frame and faded.
fn part(p: &egui::Painter, way: &Pose, s: &Shown, id: u32, m: Map, clip: Rect) -> (egui::Painter, Rect) {
    let Some((k, r)) = way.part(s, id) else { return (p.clone(), clip) };
    let clip = Rect::from_min_max(m.s(r.min), m.s(r.max)).intersect(clip);
    let mut p = p.with_clip_rect(clip);
    p.multiply_opacity(k);
    (p, clip)
}
/// A colour of the groups, quieter over the large areas of an unfolded one.
fn calm(c: Color32) -> Color32 {
    let l = (c.r() as f32 * 0.3 + c.g() as f32 * 0.59 + c.b() as f32 * 0.11) as u8;
    theme::mix(c, Color32::from_gray(l), 0.6)
}

/// The link a lone, unwired node being moved would be dropped into: the first one its body
/// touches, the nearest to its middle when there are several.
fn snap_link(st: &Studio) -> Option<Link> {
    let [id] = st.nodes.sel[..] else { return None };
    if !free(st, id) { return None }
    let n = st.project.graph.node(id)?;
    let body = Rect::from_min_size(pos2(n.pos[0], n.pos[1]), size(&st.project.graph, n)).expand(4.0);
    let mid = body.center();
    let s = st.project.graph.shown();
    st.project.graph.links.iter().copied().filter(|l| l.from != id && l.to != id).filter_map(|l| {
        let (a, b) = link_ends(&st.project.graph, &s, &l)?;
        let pts = noodle_points(a, b);
        pts.iter().any(|p| body.contains(*p)).then(|| (l, pts.iter().map(|p| p.distance(mid)).fold(f32::MAX, f32::min)))
    }).min_by(|x, y| x.1.total_cmp(&y.1)).map(|x| x.0)
}
/// Effect nodes can be lifted out of their links; the sources and the stack stay wired.
fn detachable(st: &Studio, id: u32) -> bool { st.project.graph.node(id).is_some_and(|n| !matches!(n.kind, Kind::Layer | Kind::Group | Kind::Output)) && st.project.graph.removable(id) }
/// A node can be dropped on a link when nothing is wired through it yet.
fn free(st: &Studio, id: u32) -> bool { !st.project.graph.links.iter().any(|l| l.from == id || l.to == id) }

fn home(st: &mut Studio, r: Rect) {
    let g = &st.project.graph;
    let s = g.shown();
    let b = g.nodes.iter().filter(|n| !s.hidden.contains(&n.id)).filter_map(|n| s.rect(g, n.id)).fold(Rect::NOTHING, |b, r| b.union(r));
    if !b.is_positive() { return }
    st.nodes.zoom = (r.width() / (b.width() + 80.0)).min(r.height() / (b.height() + 80.0)).clamp(0.1, 1.0);
    st.nodes.pan = -b.center().to_vec2() * st.nodes.zoom;
}

/// The colour of the header of a group: that of its row in the timeline.
fn group_color() -> Color32 { Color32::from_rgb(0x5d, 0x4d, 0x39) }
const MODE_W: f32 = 122.0;
/// Radius of the dot of a socket: it follows the zoom, and stays visible from far away.
fn socket(z: f32) -> f32 { (5.5 * z).max(1.6) }
/// The header of an unfolded group, and the dot its picture comes out of.
fn frame_bar(ui: &mut Ui, st: &mut Studio, p: &egui::Painter, m: Map, f: &Frame, k: f32, clip: Rect) {
    let Some(n) = st.project.graph.node(f.group) else { return };
    let (z, id, muted) = (m.z, f.group, n.muted);
    let name = st.project.name_of(n.obj).to_string();
    let bar = Rect::from_min_size(m.s(f.rect.min), vec2(f.rect.width(), HEAD + (BAR - HEAD) * k) * z);
    if !bar.expand(20.0).intersects(clip) && !clip.contains(m.s(f.exit)) { return }
    let round = 16.0 * z.min(1.2);
    let dim = if muted { 0.45 } else { 1.0 };
    p.rect_filled(bar, egui::Rounding { nw: round, ne: round, sw: 0.0, se: 0.0 }, theme::mix(group_color(), calm(group_color()), k).gamma_multiply(dim));
    let white = Color32::WHITE.gamma_multiply(dim);
    icons::paint(p, bar.left_center() + vec2(17.0 * z, 0.0), 15.0 * z, if k < 0.5 { &ic::DISCLOSURE_TRI_RIGHT } else { &ic::DISCLOSURE_TRI_DOWN }, white);
    icons::paint(p, bar.left_center() + vec2(38.0 * z, 0.0), 18.0 * z, &ic::FILE_FOLDER, white);
    // Its blend mode comes to the bar once there is room for it.
    let roomy = f.rect.width() > W + 60.0;
    let field = Rect::from_center_size(bar.right_center() - vec2(MODE_W / 2.0 + 10.0, 0.0) * z, vec2(MODE_W, ROW) * z);
    p.with_clip_rect(Rect::from_min_max(bar.min, pos2(if roomy { field.min.x - 4.0 } else { bar.max.x }, bar.max.y)).intersect(clip)).text(bar.left_center() + vec2(53.0 * z, 0.0), Align2::LEFT_CENTER, name, FontId::proportional(14.0 * z), white);
    p.circle(m.s(f.exit), socket(z), sock_color(Sock::Image), Stroke::new(1.0_f32, Color32::BLACK));
    if let Some(i) = roomy.then(|| mode_field(ui, st, p, id, field, z, clip)).flatten() { set_mode(st, id, i) }
}
/// The blend mode of a node, picked on it at any zoom; the list opens at full size.
fn mode_field(ui: &mut Ui, st: &Studio, p: &egui::Painter, id: u32, rect: Rect, z: f32, clip: Rect) -> Option<usize> {
    let mode = st.project.graph.mode_of(id);
    let mut picked = None;
    let open = st.nodes.menu.is_none() && rect.intersects(clip);
    let r = ui.interact(rect.intersect(clip), ui.id().with(("blend", id)), if open { Sense::click() } else { Sense::hover() });
    p.rect_filled(rect, 8.0 * z, if r.hovered() { theme::hover() } else { theme::widget() });
    p.with_clip_rect(rect.intersect(clip)).text(rect.left_center() + vec2(8.0 * z, 0.0), Align2::LEFT_CENTER, crate::node_fx::blend_name(mode), FontId::proportional(12.5 * z), theme::text());
    // A small arrow pointing down: the field opens a list.
    let a = rect.right_center() - vec2(12.0 * z, 0.0);
    let k = 4.0 * z.max(0.5);
    p.with_clip_rect(clip).add(egui::Shape::convex_polygon(vec![a + vec2(-k, -k * 0.55), a + vec2(k, -k * 0.55), a + vec2(0.0, k * 0.65)], theme::text(), Stroke::NONE));
    let pop = ui.id().with(("blend-list", id));
    if r.clicked() { ui.memory_mut(|m| m.toggle_popup(pop)) }
    egui::popup::popup_below_widget(ui, pop, &r, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_min_width(150.0);
        if let Some(i) = crate::canvas::blend_list(ui, Some(mode)) { picked = Some(i) }
        if let Some(i) = crate::canvas::hovered_blend(ui) { crate::canvas::try_blend(ui, crate::canvas::BlendTry::Node(id, i)) }
    });
    r.on_hover_text("Blend mode");
    picked
}

fn draw(ui: &mut Ui, st: &mut Studio, p: &egui::Painter, m: Map, id: u32, shown: &Shown, clip: Rect) {
    let frame = st.frame as f32;
    let auto = st.prefs.auto_key;
    let Some(n) = st.project.graph.node(id) else { return };
    let group = n.kind == Kind::Group;
    // A folded group stands for what is selected in it.
    let selected = st.nodes.sel.contains(&id) || group && st.nodes.sel.iter().any(|s| shown.hidden.contains(s)) && st.project.graph.inside(id).iter().any(|i| st.nodes.sel.contains(i));
    let spec = n.kind.spec();
    let r = Rect::from_min_size(m.s(pos2(n.pos[0], n.pos[1])), size(&st.project.graph, n) * m.z);
    if !r.intersects(clip) { return }
    let z = m.z;
    let dim = if n.muted { 0.45 } else { 1.0 };
    let round = 14.0 * z.min(1.2);
    p.rect_filled(r, round, theme::card().gamma_multiply(if n.muted { 0.8 } else { 1.0 }));
    let head = Rect::from_min_size(r.min, vec2(r.width(), HEAD * z));
    p.rect_filled(head, egui::Rounding { nw: round, ne: round, sw: 0.0, se: 0.0 }, (if n.kind.note().is_some_and(|x| x.0) { Color32::from_rgb(0x8a, 0x2f, 0x2f) } else if group { group_color() } else { cat_color(spec.cat) }).gamma_multiply(dim));
    p.rect_stroke(r, round, Stroke::new(if selected { 2.0 } else { 1.0_f32 }, if selected { theme::select() } else { theme::outline() }));
    let font = |s: f32| FontId::proportional(s * z);
    let title = if n.kind == Kind::Layer { format!("Layer: {}", st.project.name_of(n.obj)) } else if group { st.project.name_of(n.obj).to_string() } else { spec.name.to_string() };
    let text = |q: Pos2, a: Align2, t: String, c: Color32| { p.with_clip_rect(r.intersect(clip)).text(q, a, t, font(12.5), c); };
    // A group has the arrow that unfolds it.
    let x = if group { icons::paint(&p.with_clip_rect(r.intersect(clip)), head.left_center() + vec2(15.0 * z, 0.0), 15.0 * z, &ic::DISCLOSURE_TRI_RIGHT, Color32::WHITE.gamma_multiply(dim)); 18.0 } else { 0.0 };
    icons::paint(&p.with_clip_rect(r.intersect(clip)), head.left_center() + vec2((18.0 + x) * z, 0.0), 18.0 * z, n.kind.icon(), Color32::WHITE.gamma_multiply(dim));
    text(head.left_center() + vec2((32.0 + x) * z, 0.0), Align2::LEFT_CENTER, title, Color32::WHITE.gamma_multiply(dim));
    let sock = |q: Pos2, s: Sock| { p.circle(q, socket(z), sock_color(s), Stroke::new(z.clamp(0.3, 1.0), Color32::BLACK)); };
    for (i, o) in spec.outputs.iter().enumerate() {
        let q = m.s(out_pos(n, i));
        sock(q, o.1);
        text(q - vec2(10.0 * z, 0.0), Align2::RIGHT_CENTER, o.0.into(), theme::text());
    }
    if group {
        let k = st.project.members(n.obj).len();
        text(m.s(out_pos(n, 0)) - vec2((W - 10.0) * z, 0.0), Align2::LEFT_CENTER, format!("{k} layer{}", if k == 1 { "" } else { "s" }), theme::dim());
        // What is linked to nodes outside, from in there.
        let g = &st.project.graph;
        for (i, port) in g.ports(id).into_iter().enumerate() {
            let Some(o) = g.node(port.node) else { continue };
            let spec = o.kind.spec();
            let name = if matches!(o.kind, Kind::Layer | Kind::Group) { st.project.name_of(o.obj) } else { spec.name };
            let socket = if port.out { spec.outputs.get(port.socket).map(|s| s.0) } else { spec.inputs.get(port.socket).map(|s| s.0).or_else(|| spec.params.get(port.socket.checked_sub(spec.inputs.len())?).map(|s| s.0)) };
            let kind = if port.out { g.out_type(port.node, port.socket) } else { g.in_type(port.node, port.socket) };
            let q = m.s(port_pos(n, i, port.out));
            sock(q, kind.unwrap_or(Sock::Image));
            let d = vec2(10.0 * z, 0.0);
            text(if port.out { q - d } else { q + d }, if port.out { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER }, format!("{name}: {}", socket.unwrap_or("Image")), theme::text());
        }
    }
    for (i, s) in spec.inputs.iter().enumerate().filter(|_| !group) {
        let q = m.s(in_pos(&st.project.graph, n, i));
        sock(q, s.1);
        text(q + vec2(10.0 * z, 0.0), Align2::LEFT_CENTER, s.0.into(), theme::text());
    }
    if n.kind == Kind::Merge {
        let g = &st.project.graph;
        let slots = g.slot_links(id);
        let held = match st.nodes.drag { Some(Drag::Slot { merge, slot, moved: true, .. }) if merge == id => Some(slot), _ => None };
        for l in &slots {
            let q = m.s(in_pos(g, n, l.input));
            if held == Some(l.input) { p.rect_filled(Rect::from_min_max(pos2(r.min.x + 4.0 * z, q.y - ROW * 0.46 * z), pos2(r.max.x - 4.0 * z, q.y + ROW * 0.46 * z)), 6.0 * z, theme::hover()); }
            sock(q, Sock::Image);
            let (name, mode) = (slot_name(st, l.from), g.slot_mode(l.from));
            let mut right = r.max.x - 8.0 * z;
            if mode != 0 {
                let t = p.with_clip_rect(r.intersect(clip)).text(pos2(right, q.y), Align2::RIGHT_CENTER, crate::node_fx::blend_name(mode), font(11.0), theme::dim());
                right = t.min.x - 4.0 * z;
            }
            let room = Rect::from_min_max(r.min, pos2(right, r.max.y));
            p.with_clip_rect(room.intersect(clip)).text(q + vec2(10.0 * z, 0.0), Align2::LEFT_CENTER, name, font(12.5), theme::text());
        }
        // Where the row held would go.
        if let Some(k) = held.and_then(|_| ui.input(|i| i.pointer.latest_pos())).and_then(|q| gap(g, id, m.g(q))) {
            let y = m.s(pos2(0.0, n.pos[1] + HEAD + (k + 1) as f32 * ROW)).y;
            p.hline(r.min.x + 4.0 * z..=r.max.x - 4.0 * z, y, Stroke::new(3.0_f32 * z.max(0.6), theme::select()));
        }
        // The free input: linked, it becomes a slot, on top of the others.
        let q = m.s(in_pos(g, n, slots.len()));
        let hot = matches!(st.nodes.drag, Some(Drag::Link { .. }));
        p.circle(q, (if hot { 5.5 } else { 4.0 }) * z.max(0.6), if hot { theme::select() } else { Color32::from_gray(0x80) }, Stroke::new(1.0_f32, Color32::BLACK));
        text(q + vec2(10.0 * z, 0.0), Align2::LEFT_CENTER, "Link another".into(), theme::dim());
    }
    let n_in = spec.inputs.len();
    let field = |q: Pos2| Rect::from_min_max(q + vec2(10.0 * z, -ROW * 0.43 * z), pos2(r.max.x - 8.0 * z, q.y + ROW * 0.43 * z));
    let params: Vec<(Pos2, bool)> = (0..n.params.len())
        .map(|i| (m.s(in_pos(&st.project.graph, n, n_in + i)), st.project.graph.source(id, n_in + i).is_some())).collect();
    for (q, _) in &params { sock(*q, Sock::Value) }
    if n.preview {
        let area = Rect::from_min_max(pos2(r.min.x + 6.0 * z, r.max.y - (PREVIEW - 2.0) * z), r.max - vec2(6.0, 6.0) * z);
        p.rect_filled(area, 8.0 * z, Color32::from_gray(90));
        if let Some(t) = st.nodes.thumbs.get(&id) {
            let k = (area.width() / t.size_vec2().x).min(area.height() / t.size_vec2().y);
            let img = Rect::from_center_size(area.center(), t.size_vec2() * k);
            p.image(t.id(), img, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        }
    }
    // widgets only when they are large enough to hit
    let live = z > 0.55 && st.nodes.menu.is_none();
    let blend = has_mode(n.kind);
    let mut picked = None;
    let blend_rect = {
        let q = pos2(n.pos[0] + 8.0, n.pos[1] + HEAD + ROW * (spec.outputs.len() as f32));
        Rect::from_min_size(m.s(q), vec2(W - 16.0, ROW - 2.0) * z)
    };
    let names: Vec<String> = n.params.iter().map(|c| c.name.clone()).collect();
    if blend {
        picked = mode_field(ui, st, p, id, blend_rect, z, clip);
    }
    if let Some(i) = picked { set_mode(st, id, i); return }
    let Some(n) = st.project.graph.node_mut(id) else { return };
    for (i, (q, linked)) in params.iter().enumerate() {
        let fr = field(*q);
        if *linked { text(fr.left_center(), Align2::LEFT_CENTER, names[i].clone(), theme::text()); continue }
        let c = &mut n.params[i];
        let (keyed, animated) = (c.key_at(frame).is_some(), c.animated());
        // As in the panels, a slider only where the range is bounded.
        let bounded = c.max - c.min <= 2000.0;
        let top = if bounded { Rect::from_min_max(fr.min, pos2(fr.max.x, fr.min.y + 13.5 * z)) } else { fr };
        let small = |q: Pos2, a: Align2, t: String, k: Color32| { p.with_clip_rect(r.intersect(clip)).text(q, a, t, font(11.5), k); };
        small(top.left_center() + vec2(2.0 * z, 0.0), Align2::LEFT_CENTER, names[i].clone(), theme::text());
        // The mark and the colour that show an animated value everywhere else.
        let mut right = top.max.x;
        if animated || keyed {
            icons::paint(&p.with_clip_rect(r.intersect(clip)), pos2(right - 6.0 * z, top.center().y), 11.0 * z, if keyed { &ic::DECORATE_KEYFRAME } else { &ic::DECORATE_ANIMATE }, crate::timeline::ink(c));
            right -= 13.0 * z;
        }
        let ink = crate::timeline::ink(c);
        let key_menu = |ui: &mut Ui, c: &mut crate::curve::Channel| if crate::timeline::key_items(ui, c, frame) { ui.close_menu() };
        if bounded {
            let line = Rect::from_min_max(pos2(fr.min.x, top.max.y), fr.max);
            let (a, b, range) = (line.min.x + 5.0 * z, line.max.x - 5.0 * z, c.min..=c.max);
            let (mut hot, mut grow) = (false, 0.0);
            if live {
                let w = ui.interact(line.intersect(clip), ui.id().with(("node slider", id, i)), Sense::click_and_drag());
                let down = w.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
                if let (true, Some(q)) = (down, w.interact_pointer_pos()) {
                    let v = crate::widgets::from01(((q.x - a) / (b - a).max(1.0)).clamp(0.0, 1.0), &range, false);
                    // Whole numbers on a wide range, as many decimals as the pointer can tell on a small one.
                    let k = if c.max - c.min >= 100.0 { 1.0 } else if c.max - c.min >= 10.0 { 10.0 } else { 100.0 };
                    let v = ((v * k).round() / k).clamp(c.min, c.max);
                    if v != c.base(frame) { c.put(frame, v, auto) }
                }
                hot = w.hovered() || down;
                grow = crate::widgets::grow(ui, &w, hot);
                w.context_menu(|ui| key_menu(ui, c));
            }
            let t = crate::widgets::to01(c.base(frame), &range, false);
            crate::widgets::fine_line(&p.with_clip_rect(r.intersect(clip)), (a, b), line.center().y + 0.5 * z, t, grow, crate::widgets::slider_ink(true, hot), theme::hover(), 0.65 * z);
        }
        if live {
            let vr = Rect::from_min_max(pos2(fr.center().x, top.min.y), pos2(right, top.max.y));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(vr).layout(egui::Layout::right_to_left(egui::Align::Center)).id_salt((id, i)));
            child.set_clip_rect(vr.intersect(clip));
            scale_style(&mut child, z);
            let s = child.style_mut();
            s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(11.5 * z));
            s.spacing.interact_size = vec2(0.0, top.height());
            s.spacing.button_padding = vec2(3.0 * z, 0.0);
            s.visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            s.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
            s.visuals.widgets.inactive.fg_stroke.color = ink;
            let mut v = c.base(frame);
            let speed = ((c.max - c.min) / 300.0).clamp(0.005, 1.0);
            let w = child.add(egui::DragValue::new(&mut v).speed(speed).range(c.min..=c.max).max_decimals(2));
            if w.changed() { c.put(frame, v, auto) }
            w.context_menu(|ui| key_menu(ui, c));
        } else { small(pos2(right - 3.0 * z, top.center().y), Align2::RIGHT_CENTER, format!("{:.1}", c.eval(frame)), ink) }
    }
}

/// Widgets inside a node follow the canvas zoom.
fn scale_style(ui: &mut Ui, z: f32) {
    let s = ui.style_mut();
    for t in [egui::TextStyle::Button, egui::TextStyle::Body] { s.text_styles.insert(t, FontId::proportional(12.5 * z)); }
    s.spacing.interact_size.y = ROW * 0.82 * z;
    s.spacing.button_padding = vec2(4.0, 1.0) * z;
    s.spacing.icon_width = 11.0 * z;
    s.spacing.combo_width = 20.0;
    s.drag_value_text_style = egui::TextStyle::Button;
}

enum Hit { Out(u32, usize), In(u32, usize), Node(u32), /** The arrow of a group. */ Fold(u32), /** A corner of an unfolded group: its left, its top. */ Corner(u32, bool, bool), /** A row of a merge. */ Slot(u32, usize), Nothing }
fn corner(r: Rect, left: bool, top: bool) -> Pos2 { pos2(if left { r.min.x } else { r.max.x }, if top { r.min.y } else { r.max.y }) }
/// On the screen: the output of a node, and the free dot of a merge.
#[cfg(test)]
pub fn ends_for_test(st: &Studio, from: u32, merge: u32) -> (Pos2, Pos2) {
    let (g, m) = (&st.project.graph, Map { c: st.nodes.middle, pan: st.nodes.pan, z: st.nodes.zoom });
    (m.s(out_pos(g.node(from).unwrap(), 0)), m.s(in_pos(g, g.node(merge).unwrap(), g.slots(merge))))
}
/// The socket nearest to a finger, an output or an input only if `out` says so.
fn socket_near(st: &Studio, q: Pos2, z: f32, out: Option<bool>) -> Option<Hit> {
    let g = &st.project.graph;
    let shown = g.shown();
    let mut near = ((22.0 / z).min(40.0), None);
    let mut see = |at: Pos2, is_out: bool, h: Hit| { let d = at.distance(q); if d < near.0 && out.is_none_or(|o| o == is_out) { near = (d, Some(h)) } };
    for (p, at) in &shown.ports { see(*at, p.out, if p.out { Hit::Out(p.node, p.socket) } else { Hit::In(p.node, p.socket) }) }
    for n in g.nodes.iter().filter(|n| !shown.hidden.contains(&n.id) && shown.frame(n.id).is_none()) {
        for i in 0..n.kind.spec().outputs.len() { see(out_pos(n, i), true, Hit::Out(n.id, i)) }
        for i in 0..inputs(g, n) + n.params.len() { see(in_pos(g, n, i), false, Hit::In(n.id, i)) }
    }
    for f in &shown.frames { see(f.exit, true, Hit::Out(f.group, 0)) }
    near.1
}
fn hit(st: &Studio, q: Pos2, z: f32) -> Hit { hit_for(st, q, z, None) }
/// What is at a point. A finger, which hides what it aims at, gets the nearest socket around.
fn hit_for(st: &Studio, q: Pos2, z: f32, out: Option<bool>) -> Hit {
    if st.nodes.touch { if let Some(h) = socket_near(st, q, z, out) { return h } }
    let tol = 9.0 / z.min(1.0);
    let g = &st.project.graph;
    let shown = g.shown();
    for (p, at) in &shown.ports { if at.distance(q) < tol { return if p.out { Hit::Out(p.node, p.socket) } else { Hit::In(p.node, p.socket) } } }
    let arrow = |r: Rect, h: f32| Rect::from_min_size(r.min, vec2(28.0, h)).contains(q);
    for n in g.nodes.iter().rev().filter(|n| !shown.hidden.contains(&n.id) && shown.frame(n.id).is_none()) {
        let s = n.kind.spec();
        for i in 0..s.outputs.len() { if out_pos(n, i).distance(q) < tol { return Hit::Out(n.id, i) } }
        for i in 0..inputs(g, n) + n.params.len() { if in_pos(g, n, i).distance(q) < tol { return Hit::In(n.id, i) } }
        let r = Rect::from_min_size(pos2(n.pos[0], n.pos[1]), size(g, n));
        if !r.contains(q) { continue }
        if n.kind == Kind::Group && arrow(r, HEAD) { return Hit::Fold(n.id) }
        if n.kind == Kind::Merge { if let Some(i) = (0..g.slots(n.id)).find(|i| (in_pos(g, n, *i).y - q.y).abs() < ROW / 2.0) { return Hit::Slot(n.id, i) } }
        return Hit::Node(n.id);
    }
    for f in shown.frames.iter().rev() {
        if f.exit.distance(q) < tol { return Hit::Out(f.group, 0) }
        for (left, top) in [(true, true), (false, true), (true, false), (false, false)] { if corner(f.rect, left, top).distance(q) < tol.min(16.0) { return Hit::Corner(f.group, left, top) } }
        if arrow(f.rect, BAR) { return Hit::Fold(f.group) }
        if Rect::from_min_size(f.rect.min, vec2(f.rect.width(), BAR)).contains(q) { return Hit::Node(f.group) }
    }
    Hit::Nothing
}

fn size_cursor(left: bool, top: bool) -> egui::CursorIcon { if left == top { egui::CursorIcon::ResizeNwSe } else { egui::CursorIcon::ResizeNeSw } }
fn interact(ui: &mut Ui, st: &mut Studio, resp: &egui::Response, m: Map, pointer: Pos2, q: Pos2) {
    let over = resp.contains_pointer() && st.nodes.menu.is_none();
    if over && st.nodes.drag.is_none() { if let Hit::Corner(_, l, t) = hit(st, q, m.z) { ui.ctx().set_cursor_icon(size_cursor(l, t)) } }
    if over {
        let (s, z) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
        // The fingers carry what is between them; the wheel and the trackpad zoom about the pointer.
        let (k, q, shift) = match st.view.nav.take() {
            Some(n) if n.fit => { frame_all(st); ui.ctx().request_repaint(); (1.0, q, Vec2::ZERO) }
            // Taken again by the fingers on its way: from where it is seen.
            Some(n) if st.nodes.glide.as_ref().is_some_and(|a| a.fold.is_none()) => { (st.nodes.pan, st.nodes.zoom) = st.nodes.seen_view(); st.nodes.glide = None; (n.zoom, m.g(n.middle), n.shift) }
            Some(n) => (n.zoom, m.g(n.middle), n.shift),
            None if st.view.fingers => (1.0, q, Vec2::ZERO),
            None => ((s * 0.003 * st.prefs.zoom_speed).exp() * z.powf(st.prefs.zoom_speed), q, Vec2::ZERO),
        };
        let nz = (st.nodes.zoom * k).clamp(0.15, 2.5);
        st.nodes.pan += shift - q.to_vec2() * (nz - st.nodes.zoom);
        st.nodes.zoom = nz;
    }
    let (mods, delta, down, middle, primary) = ui.input(|i| (
        i.modifiers, i.pointer.delta(), i.pointer.any_down(), i.pointer.button_pressed(PointerButton::Middle),
        i.pointer.button_pressed(PointerButton::Primary),
    ));
    if over && middle { st.nodes.drag = Some(if mods.command { Drag::Zoom(q) } else { Drag::Pan }) }
    if primary && st.nodes.menu.is_none() && resp.is_pointer_button_down_on() {
        st.nodes.drag = Some(match hit(st, q, m.z) {
            Hit::Out(from, out) => Drag::Link { from, out },
            Hit::In(to, input) => match st.project.graph.source(to, input) {
                // Pulling a connected input detaches the noodle so it can be rerouted.
                Some(l) => { st.project.graph.unlink(|x| *x == l); Drag::Link { from: l.from, out: l.out } }
                None => Drag::Back { to, input },
            },
            Hit::Fold(id) => { fold(st, id); return }
            Hit::Corner(group, left, top) => {
                if !mods.shift { st.nodes.sel = vec![group]; select_owner(st, group) }
                Drag::Size { group, left, top, from: q, was: st.project.graph.node(group).map_or([0.0; 4], |n| n.room) }
            }
            Hit::Slot(merge, slot) if !mods.any() => { st.nodes.sel = vec![merge]; Drag::Slot { merge, slot, from: q, moved: false } }
            Hit::Node(id) | Hit::Slot(id, _) => {
                let s = &mut st.nodes.sel;
                let toggle = (mods.shift && s.contains(&id)).then_some(id);
                if mods.shift { if !s.contains(&id) { s.push(id) } }
                else if !s.contains(&id) { *s = vec![id] }
                select_owner(st, id);
                // Alt lifts the node out of the links it is on.
                if mods.alt && detachable(st, id) { st.project.graph.extract(id); st.nodes.sel = vec![id] }
                Drag::Move { toggle, moved: 0.0, held: id, ahead: Vec2::ZERO }
            }
            Hit::Nothing if mods.alt => Drag::Cut(vec![pointer]),
            Hit::Nothing => { if !mods.shift { st.nodes.sel.clear() } Drag::Box(pointer) }
        });
    }
    if let Some(mut d) = st.nodes.drag.take() {
        if let Drag::Move { moved, .. } = &mut d { *moved += delta.length() }
        if let Drag::Cut(pts) = &mut d {
            if down { if pts.last().is_none_or(|l| l.distance(pointer) > 3.0) { pts.push(pointer) } }
            else {
                let line: Vec<Pos2> = pts.iter().map(|q| m.g(*q)).collect();
                let gone = cut_links(st, &line);
                st.project.graph.unlink(|l| gone.contains(l));
            }
        }
        if let Drag::Slot { from, moved, .. } = &mut d { *moved |= from.distance(q) * m.z > 6.0 }
        let mut step = delta / m.z;
        if let (Drag::Move { moved, held, ahead, .. }, true) = (&mut d, st.prefs.node_grid) {
            // The corner of the node held goes from dot to dot, the others keep their distances.
            *ahead += step;
            let corner = st.project.graph.shown().rect(&st.project.graph, *held).map_or(Pos2::ZERO, |r| r.min);
            let to = ((corner + *ahead).to_vec2() / GRID).round() * GRID;
            step = if *moved > 3.0 { to - corner.to_vec2() } else { Vec2::ZERO };
            *ahead -= step;
        }
        match (&d, down) {
            (Drag::Slot { merge, slot, moved: true, .. }, false) => if let Some(k) = gap(&st.project.graph, *merge, q) { move_slot(st, *merge, *slot, k) },
            (Drag::Size { group, left, top, from, was }, _) => {
                st.project.graph.stretch(*group, *was, *left, *top, q - *from);
                ui.ctx().set_cursor_icon(size_cursor(*left, *top));
                let id = *group;
                if !down && st.project.graph.node(id).is_some_and(|n| n.room != *was) { glide(st, None, |st| st.project.graph.settle_frame(id)) }
            }
            (Drag::Pan, _) => st.nodes.pan += delta,
            (Drag::Zoom(at), _) => {
                let nz = (st.nodes.zoom * crate::canvas::zoom_drag(delta, st.prefs.zoom_speed)).clamp(0.15, 2.5);
                st.nodes.pan -= at.to_vec2() * (nz - st.nodes.zoom);
                st.nodes.zoom = nz;
            }
            (Drag::Move { moved, .. }, true) => if delta != Vec2::ZERO {
                let ids = st.nodes.sel.clone();
                st.project.graph.carry(&ids, step);
                // Free nodes, linked to nothing, leave the order of the others alone.
                if *moved > 3.0 && ids.iter().any(|id| !free(st, *id)) { st.project.graph.manual = true }
            },
            (Drag::Move { toggle, moved, .. }, false) => {
                if let (Some(id), true) = (toggle, *moved < 3.0) { st.nodes.sel.retain(|x| x != id) }
                // Held Shift drops the node into the link under it.
                else if mods.shift { if let (Some(l), [id]) = (snap_link(st), &st.nodes.sel[..]) { let id = *id; st.project.graph.splice(id, l); } }
            }
            (Drag::Link { from, out }, false) => match hit_for(st, q, m.z, Some(false)) {
                Hit::In(to, i) | Hit::Slot(to, i) => if !link(st, *from, *out, to, i) { st.status = "These sockets cannot be connected".into() },
                // Dropped on a node body: use its first compatible free input.
                Hit::Node(to) if to != *from => {
                    let g = &mut st.project.graph;
                    let t = g.out_type(*from, *out);
                    let i = (0..g.node(to).map_or(0, |n| inputs(g, n) + n.params.len())).find(|i| g.in_type(to, *i).is_some_and(|x| (x == Sock::Value) == (t == Some(Sock::Value))) && g.source(to, *i).is_none());
                    if let Some(i) = i { link(st, *from, *out, to, i); }
                }
                _ => {}
            },
            (Drag::Back { to, input }, false) => if let Hit::Out(from, out) = hit_for(st, q, m.z, Some(true)) {
                if !link(st, from, out, *to, *input) { st.status = "These sockets cannot be connected".into() }
            },
            (Drag::Box(a), false) => {
                let r = Rect::from_two_pos(m.g(*a), q);
                let s = st.project.graph.shown();
                for n in st.project.graph.nodes.iter().filter(|n| !s.hidden.contains(&n.id)) {
                    let Some(nr) = s.rect(&st.project.graph, n.id) else { continue };
                    // A frame is taken whole, or what is in it.
                    if (if s.frame(n.id).is_some() { r.contains_rect(nr) } else { r.intersects(nr) }) && !st.nodes.sel.contains(&n.id) { st.nodes.sel.push(n.id) }
                }
            }
            _ => {}
        }
        if down { st.nodes.drag = Some(d) }
        ui.ctx().request_repaint();
    }
    if over && resp.double_clicked() { if let Hit::Node(id) = hit(st, q, m.z) { if st.project.graph.node(id).is_some_and(|n| n.kind == Kind::Group) { st.nodes.drag = None; fold(st, id) } } }
    if over && !ui.ctx().wants_keyboard_input() {
        let hit = |m, k| ui.input_mut(|i| i.consume_key(m, k));
        if hit(Modifiers::SHIFT, Key::A) { open_menu(st, pointer) }
        if hit(Modifiers::NONE, Key::A) { select_all(st) }
        if hit(Modifiers::NONE, Key::M) { mute(st) }
        if hit(Modifiers::NONE, Key::P) { preview(st) }
        if hit(Modifiers::NONE, Key::X) || hit(Modifiers::NONE, Key::Delete) { delete(st) }
        if hit(Modifiers::NONE, Key::Home) { frame_all(st) }
        if hit(Modifiers::SHIFT, Key::D) { duplicate(st) }
    }
}

/// The value whose line is at a point of the graph: its node and its number there.
fn param_at(st: &Studio, q: Pos2) -> Option<(u32, usize)> {
    let Hit::Node(id) = hit(st, q, 1.0) else { return None };
    let n = st.project.graph.node(id)?;
    let first = n.kind.spec().inputs.len();
    let i = (0..n.params.len()).find(|i| (in_pos(&st.project.graph, n, first + i).y - q.y).abs() < ROW / 2.0)?;
    st.project.graph.source(id, first + i).is_none().then_some((id, i))
}

/// Everything a node, or the empty canvas, can do.
fn node_menu(ui: &mut Ui, st: &mut Studio, pointer: Pos2) {
    ui.set_min_width(210.0);
    let sel = st.nodes.sel.clone();
    let g = &st.project.graph;
    let kinds: Vec<Kind> = sel.iter().filter_map(|id| g.node(*id).map(|n| n.kind)).collect();
    let item = |ui: &mut Ui, i: &icons::Icon, t: &str, k: &str| { let r = ui.add(icons::button(ui, i, t).shortcut_text(k)); if r.clicked() { ui.close_menu() } r.clicked() };
    // Opened on the line of a value: its keyframes come first.
    if let Some((id, i)) = st.nodes.at.and_then(|q| param_at(st, q)).filter(|p| sel == [p.0]) {
        let f = st.frame as f32;
        if let Some(c) = st.project.graph.node_mut(id).and_then(|n| n.params.get_mut(i)) {
            ui.label(egui::RichText::new(c.name.as_str()).strong().color(theme::strong()));
            if crate::timeline::key_items(ui, c, f) { ui.close_menu() }
            ui.separator();
        }
    }
    let g = &st.project.graph;
    if let [id] = sel[..] {
        let name = g.node(id).map_or(String::new(), |n| match n.kind { Kind::Layer | Kind::Group => st.project.name_of(n.obj).to_string(), k => k.spec().name.to_string() });
        ui.label(egui::RichText::new(name).strong().color(theme::strong()));
    } else if !sel.is_empty() { ui.label(egui::RichText::new(format!("{} nodes", sel.len())).strong().color(theme::strong())); }
    if !sel.is_empty() {
        let muted = sel.iter().all(|id| g.node(*id).is_some_and(|n| n.muted));
        if item(ui, &ic::MUTE_IPO_ON, if muted { "Unmute" } else { "Mute" }, "M") { mute(st) }
        if item(ui, &ic::HIDE_OFF, "Preview on the node", "P") { preview(st) }
        if kinds.iter().any(|k| !matches!(k, Kind::Layer | Kind::Group | Kind::Output)) && item(ui, &ic::DUPLICATE, "Duplicate", "Shift D") { duplicate(st) }
        if let [id] = sel[..] {
            if kinds.iter().all(|k| has_mode(*k)) {
                ui.menu_button("Blend mode", |ui| {
                    let mode = st.project.graph.mode_of(id);
                    if let Some(i) = crate::canvas::blend_list(ui, Some(mode)) { set_mode(st, id, i); ui.close_menu() }
                    if let Some(i) = crate::canvas::hovered_blend(ui) { crate::canvas::try_blend(ui, crate::canvas::BlendTry::Node(id, i)) }
                });
            }
        }
        if let ([id], [Kind::Group]) = (&sel[..], &kinds[..]) {
            let (open, apart) = st.project.graph.node(*id).map_or((false, false), |n| (n.open, n.apart));
            if item(ui, if open { &ic::DISCLOSURE_TRI_RIGHT } else { &ic::DISCLOSURE_TRI_DOWN }, if open { "Fold" } else { "Unfold" }, "") { fold(st, *id) }
            // A group from before 0.2.40, kept as it was.
            if apart && item(ui, &ic::OVERLAY, "Blend with the layers below", "") { if let Some(n) = st.project.graph.node_mut(*id) { n.apart = false } }
        }
        if sel.len() == 2 && !kinds.contains(&Kind::Output) && item(ui, &ic::OVERLAY, "Join with a Blend", "") { join(st, Kind::Blend, pointer); }
        if item(ui, &ic::UNLINKED, "Disconnect", "") { disconnect(st) }
        if item(ui, &ic::NODE_INSERT_ON, "Insert a node after…", "") {
            if let [id] = sel[..] { if let Some(l) = st.project.graph.links.iter().copied().find(|l| l.from == id) { open_menu(st, pointer); st.nodes.splice = Some(l) } else { open_menu(st, pointer) } }
        }
        if kinds.iter().any(|k| matches!(k, Kind::Layer | Kind::Group)) && item(ui, &ic::RENDERLAYERS, "Select in the timeline", "") { if let [id] = sel[..] { select_owner(st, id) } }
        if item(ui, &ic::ZOOM_SELECTED, "Frame selected", "") { frame_all(st) }
        if item(ui, &ic::TRASH, "Delete", "X") { delete(st) }
        ui.separator();
    }
    if item(ui, &ic::ADD, "Add node…", "Shift A") { open_menu(st, pointer) }
    if item(ui, &ic::SELECT_EXTEND, "Select all", "A") { select_all(st) }
    if item(ui, &ic::NODETREE, "Arrange the nodes", "") { arrange(st) }
    if item(ui, &ic::ZOOM_ALL, "Frame all", "Home") { frame_all(st) }
}
#[cfg(test)]
pub fn duplicate_selected(st: &mut Studio) { duplicate(st) }
/// Copies of the selected effect nodes, a little lower; sources and the output stay unique.
fn duplicate(st: &mut Studio) { crate::repeat::run(st, "Duplicate nodes", duplicate_nodes) }
fn duplicate_nodes(st: &mut Studio) {
    let mut new = vec![];
    for id in st.nodes.sel.clone() {
        let Some(n) = st.project.graph.node(id).filter(|n| !matches!(n.kind, Kind::Layer | Kind::Group | Kind::Output)).cloned() else { continue };
        let c = st.project.graph.add(n.kind, [n.pos[0] + 30.0, n.pos[1] + 40.0]);
        if let Some(m) = st.project.graph.node_mut(c) { (m.params, m.blend, m.muted, m.preview) = (n.params, n.blend, n.muted, n.preview) }
        new.push(c);
    }
    if !new.is_empty() { st.nodes.sel = new }
}
/// The name of what a slot of a merge holds.
fn slot_name(st: &Studio, from: u32) -> String {
    let g = &st.project.graph;
    match g.node(from) {
        Some(n) if matches!(n.kind, Kind::Layer | Kind::Group) || g.plain_fx(from) => match g.carrier(from).and_then(|c| g.node(c)) { Some(c) => st.project.name_of(c.obj).to_string(), None => n.kind.spec().name.into() },
        Some(n) => n.kind.spec().name.into(),
        None => String::new(),
    }
}
fn set_mode(st: &mut Studio, id: u32, mode: usize) {
    crate::repeat::first(st, &format!("Blend mode {}", crate::node_fx::blend_name(mode)), |st| st.project.graph.set_mode(id, mode), move |st| for id in st.nodes.sel.clone() { st.project.graph.set_mode(id, mode) })
}
/// The two selected nodes laid one over the other by a new node, in their place in the picture.
fn join(st: &mut Studio, k: Kind, at: Pos2) -> bool {
    let [a, b] = st.nodes.sel[..] else { return false };
    let mut done = false;
    crate::repeat::first(st, &format!("Join with {}", k.spec().name), |st| {
        let id = st.project.graph.add(k, [at.x, at.y]);
        done = st.project.graph.join(id, a, b);
        if done { st.nodes.sel = vec![id] } else { st.project.graph.remove(id) }
    }, move |st| { join(st, k, Pos2::ZERO); });
    if !done { st.status = "These nodes cannot be joined".into() }
    done
}
/// The layers selected in the timeline, the Stage panel or on the canvas have their nodes
/// selected too.
pub fn follow(st: &mut Studio) {
    let now = selected(st);
    let ask = std::mem::take(&mut st.nodes.ask);
    if !ask && st.nodes.seen.as_ref() == Some(&now) { return }
    // The first time, a selection already there stays.
    let first = st.nodes.seen.is_none() && !st.nodes.sel.is_empty();
    let g = &st.project.graph;
    // The active layer last: it is the one the Node panel shows.
    let mut ids: Vec<u32> = now.1.iter().filter_map(|o| g.nodes.iter().find(|n| matches!(n.kind, Kind::Layer | Kind::Group) && n.obj == *o)).map(|n| n.id).collect();
    if let Some(i) = ids.iter().position(|i| g.node(*i).is_some_and(|n| n.obj == now.0)) { let a = ids.remove(i); ids.push(a) }
    if !first && !ids.is_empty() && st.nodes.drag.is_none() { st.nodes.sel = ids }
    st.nodes.seen = Some(now);
}
fn selected(st: &Studio) -> (u32, Vec<u32>) {
    let l = if st.project.group(st.obj).is_some() { vec![st.obj] } else if st.project.column_of(st.obj).is_some() { crate::timeline::selected_layers(st) } else { vec![] };
    (st.obj, l)
}
/// Selecting a Layer node also selects its timeline layer.
fn select_owner(st: &mut Studio, id: u32) {
    if let Some(n) = st.project.graph.node(id).filter(|n| n.kind == Kind::Layer) {
        if let Some(c) = st.project.column_of(n.obj) { st.select_column(c) }
    }
    if let Some(n) = st.project.graph.node(id).filter(|n| n.kind == Kind::Group) { let o = n.obj; st.select_group(o) }
    // Selected from here: the nodes stay selected as they are.
    st.nodes.seen = Some(selected(st));
    st.nodes.ask = false;
}
fn disconnect(st: &mut Studio) {
    crate::repeat::run(st, "Disconnect", |st| {
        let s = st.nodes.sel.clone();
        st.project.graph.unlink(|l| s.contains(&l.from) || s.contains(&l.to))
    })
}
fn mute(st: &mut Studio) { crate::repeat::run(st, "Mute nodes", mute_nodes) }
fn mute_nodes(st: &mut Studio) {
    seen(st);
    for id in st.nodes.sel.clone() { if let Some(n) = st.project.graph.node_mut(id).filter(|n| n.kind != Kind::Output) { n.muted = !n.muted } }
}
fn preview(st: &mut Studio) { crate::repeat::run(st, "Preview on the node", preview_nodes) }
fn preview_nodes(st: &mut Studio) {
    seen(st);
    for id in st.nodes.sel.clone() {
        if let Some(n) = st.project.graph.node_mut(id).filter(|n| !n.kind.spec().outputs.iter().any(|o| o.1 == Sock::Value)) { n.preview = !n.preview }
    }
}
/// Only nodes that can be seen: a layer selected in the timeline may be in a folded group.
fn seen(st: &mut Studio) { let s = st.project.graph.shown(); st.nodes.sel.retain(|n| !s.hidden.contains(n)) }
/// The output and layer sources belong to the project; everything else can go.
fn delete(st: &mut Studio) { crate::repeat::run(st, "Delete nodes", delete_nodes) }
fn delete_nodes(st: &mut Studio) {
    seen(st);
    for id in std::mem::take(&mut st.nodes.sel) {
        match st.project.graph.node(id).map(|n| n.kind) {
            Some(Kind::Output) => st.status = "The output node cannot be deleted".into(),
            Some(Kind::Layer) => st.status = "Delete the layer in the timeline to remove its node".into(),
            Some(Kind::Group) => st.status = "Ungroup the layers in the timeline to remove this node".into(),
            _ if !st.project.graph.removable(id) => st.status = "This Merge holds the layers together: it cannot be deleted".into(),
            _ => st.project.graph.remove(id),
        }
    }
    if !st.project.graph.manual { st.project.graph.tidy_nodes() }
}

fn open_menu(st: &mut Studio, at: Pos2) {
    st.nodes.menu = Some(at);
    st.nodes.search.clear();
    st.nodes.focus = true;
}

fn add_menu(ui: &mut Ui, st: &mut Studio, m: Map, clip: Rect) {
    let Some(at) = st.nodes.menu else { return };
    let mut pick = None;
    let q = st.nodes.search.to_lowercase();
    let usable = |k: &Kind| !matches!(k, Kind::Layer | Kind::Group | Kind::Output);
    let shown: Vec<Kind> = crate::node_fx::all().into_iter().filter(usable).filter(|k| k.spec().name.to_lowercase().contains(&q)).collect();
    let first = ui.input(|i| i.key_pressed(Key::Enter)).then(|| shown.first().copied()).flatten();
    let root = egui::Id::new("add-node");
    crate::popup::begin(ui.ctx(), root);
    let area = egui::Area::new(egui::Id::new("add-node")).order(egui::Order::Foreground).fixed_pos(at).constrain(true).show(ui.ctx(), |ui| {
        crate::popup::frame(ui).show(ui, |ui| {
            crate::popup::style(ui);
            ui.set_width(200.0);
            ui.label(egui::RichText::new("Add Node").color(theme::strong()));
            let e = ui.add(egui::TextEdit::singleline(&mut st.nodes.search).margin(egui::vec2(8.0, 4.0)).hint_text("Search…"));
            if st.nodes.focus { e.request_focus(); st.nodes.focus = false }
            ui.separator();
            if q.is_empty() {
                for cat in CATEGORIES {
                    let list: Vec<Kind> = shown.iter().copied().filter(|k| k.spec().cat == cat).collect();
                    if list.is_empty() { continue }
                    // Each category opens its nodes in a card to the side, on hover.
                    crate::popup::flyout(ui, list[0].icon(), cat, |ui| for k in &list {
                        let b = icons::button(ui, k.icon(), k.spec().name).min_size(egui::vec2(160.0, 0.0));
                        let mut r = ui.add(b);
                        if let Some((_, t)) = k.note() { r = r.on_hover_text(t) }
                        if r.clicked() { pick = Some(*k) }
                    });
                }
            } else {
                for k in &shown {
                    let b = icons::button(ui, k.icon(), k.spec().name).min_size(egui::vec2(ui.min_rect().width(), 0.0));
                    if ui.add(b).on_hover_text(k.spec().cat).clicked() { pick = Some(*k) }
                }
                if shown.is_empty() { ui.weak("No match"); }
            }
        });
    });
    if let Some(k) = pick.or(first) {
        let g = m.g(clip.clamp(at));
        let splice = st.nodes.splice.take();
        if splice.is_none() && st.nodes.sel.len() == 2 && matches!(k, Kind::Blend | Kind::MaskMix) && join(st, k, g) { st.nodes.menu = None; return }
        crate::repeat::first(st, &format!("Add {}", k.spec().name), |st| {
            let id = add_at(st, k, g);
            if let Some(l) = splice { st.project.graph.splice(id, l); }
        }, move |st| {
            // Again: beside the selected node, on no link.
            let at = st.nodes.sel.last().and_then(|n| st.project.graph.node(*n)).map_or([g.x - W / 2.0, g.y - HEAD], |n| [n.pos[0] + 30.0, n.pos[1] + 40.0]);
            st.nodes.sel = vec![st.project.graph.add(k, at)];
        });
        st.nodes.menu = None;
        return;
    }
    // A press outside the menu and its open category closes it.
    let outside = crate::popup::end(ui.ctx(), root, area.response.rect);
    if outside || ui.input(|i| i.key_pressed(Key::Escape)) { st.nodes.menu = None; st.nodes.splice = None }
}

/// Create a node at the cursor; if a noodle is under it, splice into that noodle.
fn add_at(st: &mut Studio, k: Kind, g: Pos2) -> u32 {
    let link = hit_link(st, g, None);
    let id = st.project.graph.add(k, [g.x - W / 2.0, g.y - HEAD]);
    // Put on a link, it takes its place in the row.
    if let Some(l) = link { if st.project.graph.splice(id, l) && !st.project.graph.manual { st.project.graph.tidy_nodes() } }
    st.nodes.sel = vec![id];
    id
}

fn thumbnails(ctx: &egui::Context, st: &mut Studio) {
    let want: Vec<u32> = st.project.graph.nodes.iter().filter(|n| n.preview).map(|n| n.id).collect();
    // Kept as they are while something is dragged; brought up to date on release.
    if want.is_empty() || st.view.busy() || ctx.input(|i| i.pointer.any_down()) { return }
    let all = want.iter().all(|id| st.nodes.thumbs.contains_key(id));
    if all && st.nodes.thumb_key.1 == st.frame && st.nodes.thumb_gen == crate::addons::generation() && render::same_frames(&mut st.nodes.thumb_key.0, &st.project) { return }
    let scale = 320.0 / st.project.width as f32;
    let imgs = render::with_ctx(&st.project, st.frame, scale, |c| want.iter().map(|id| (*id, c.image(*id))).collect::<Vec<_>>());
    st.nodes.thumbs = imgs.into_iter().map(|(id, pm)| (id, ctx.load_texture("node", render::image(&pm), egui::TextureOptions::LINEAR))).collect();
    st.nodes.thumb_gen = crate::addons::generation();
    st.nodes.thumb_key = (Some(std::sync::Arc::new(st.project.clone())), st.frame);
}

#[cfg(test)]
impl NodeEd {
    pub fn view(&self) -> (Vec2, f32) { (self.pan, self.zoom) }
    pub fn look(&mut self, pan: Vec2, zoom: f32) { (self.pan, self.zoom, self.home) = (pan, zoom, false) }
}
#[cfg(test)]
mod tests {
    use super::*;
    /// The slider under a parameter sets it without moving the node; a right click on it changes nothing.
    #[test]
    fn a_parameter_is_dragged_along_its_line_in_the_node() {
        let mut st = Studio::new();
        let obj = st.obj;
        let id = st.project.graph.add_fx(obj, Kind::Blend).unwrap();
        let n = st.project.graph.node(id).unwrap().clone();
        let q = in_pos(&st.project.graph, &n, 3);
        st.nodes.look(-q.to_vec2(), 1.0);
        let ctx = egui::Context::default();
        let mut t = 0.0;
        let mut run = |st: &mut Studio, events: Vec<egui::Event>| {
            t += 0.1;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0))), time: Some(t), events, ..Default::default() };
            let _ = ctx.run(input, |ctx| { egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |c| ui(c, st)); });
        };
        let button = |pos, button, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
        run(&mut st, vec![]);
        // The line goes from 15 to W - 13 points of the node's left edge, in the lower part of the row.
        let at = |k: f32| pos2(500.0 + 15.0 + (W - 28.0) * k, 350.0 + 6.0);
        run(&mut st, vec![egui::Event::PointerMoved(at(0.7))]);
        run(&mut st, vec![button(at(0.7), PointerButton::Secondary, true)]);
        run(&mut st, vec![button(at(0.7), PointerButton::Secondary, false)]);
        let value = |st: &Studio| st.project.graph.node(id).unwrap().params[0].base(0.0);
        assert_eq!(value(&st), 100.0);
        run(&mut st, vec![egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        run(&mut st, vec![egui::Event::PointerMoved(at(0.5))]);
        run(&mut st, vec![button(at(0.5), PointerButton::Primary, true)]);
        assert_eq!(value(&st), 50.0);
        run(&mut st, vec![egui::Event::PointerMoved(at(0.25))]);
        run(&mut st, vec![button(at(0.25), PointerButton::Primary, false)]);
        assert_eq!(value(&st), 25.0);
        assert!(st.project.graph.node(id).unwrap().pos == n.pos, "the node stays");
        assert!(st.project.graph.node(id).unwrap().params[0].keys.is_empty(), "no key was asked for");
        // On its name, and on its line: the first choice of the menu is its keyframe.
        for (k, q) in [pos2(500.0 + 40.0, 350.0 - 6.0), at(0.6)].into_iter().enumerate() {
            st.frame = 4 + k;
            run(&mut st, vec![egui::Event::PointerMoved(q)]);
            for pressed in [true, false] { run(&mut st, vec![button(q, PointerButton::Secondary, pressed)]) }
            for _ in 0..4 { run(&mut st, vec![]) }
            let row = q + vec2(40.0, if k == 0 { 38.0 } else { 16.0 });
            run(&mut st, vec![egui::Event::PointerMoved(row)]);
            for pressed in [true, false] { run(&mut st, vec![button(row, PointerButton::Primary, pressed)]) }
            for _ in 0..4 { run(&mut st, vec![]) }
            let keys: Vec<f32> = st.project.graph.node(id).unwrap().params[0].keys.iter().map(|k| k.frame).collect();
            assert_eq!(keys, [4.0, 5.0][..=k], "{q:?}");
        }
    }
    #[test]
    fn adding_on_a_noodle_splices_and_badges_follow() {
        let mut st = Studio::new();
        let obj = st.project.columns[0].obj;
        let c = st.project.graph.chain(obj).unwrap();
        let (a, b) = (st.project.graph.node(c.layer).unwrap().clone(), st.project.graph.node(c.end.unwrap().to).unwrap().clone());
        let (p, q) = (out_pos(&a, 0), in_pos(&st.project.graph, &b, 0));
        let id = add_at(&mut st, Kind::Gaussian, p + (q - p) * 0.5);
        assert_eq!(st.project.graph.chain(obj).unwrap().fx, [id]);
        let lone = add_at(&mut st, Kind::Hsv, pos2(0.0, 5000.0));
        assert!(free(&st, lone));
        st.nodes.sel = vec![id, c.layer];
        delete(&mut st);
        assert!(st.project.graph.chain(obj).unwrap().fx.is_empty());
        assert!(st.project.graph.plain_stack(&|_| true).is_some());
    }
    #[test]
    fn a_lone_node_held_over_a_link_snaps_into_it() {
        let mut st = Studio::new();
        let obj = st.project.columns[0].obj;
        let c = st.project.graph.chain(obj).unwrap();
        let (a, b) = (st.project.graph.node(c.layer).unwrap().clone(), st.project.graph.node(c.end.unwrap().to).unwrap().clone());
        let mid = out_pos(&a, 0) + (in_pos(&st.project.graph, &b, 0) - out_pos(&a, 0)) * 0.5;
        let lone = add_at(&mut st, Kind::Hsv, pos2(0.0, 5000.0));
        st.nodes.sel = vec![lone];
        assert!(snap_link(&st).is_none(), "far from any link");
        st.project.graph.node_mut(lone).unwrap().pos = [mid.x - W / 2.0, mid.y - HEAD];
        let l = snap_link(&st).expect("over the link");
        assert_eq!(st.project.graph.splice_ports(lone, l), Some((0, 0)), "the preview shows the ports splicing will use");
        st.project.graph.splice(lone, l);
        assert_eq!(st.project.graph.chain(obj).unwrap().fx, [lone]);
        st.nodes.sel = vec![c.layer];
        assert!(snap_link(&st).is_none(), "a wired node is not dropped into links");
        // Alt lifts it out again, and the stack stays wired.
        st.project.graph.extract(lone);
        assert!(free(&st, lone) && st.project.graph.chain(obj).unwrap().fx.is_empty());
        assert!(st.project.graph.node(lone).is_some());
        // As soon as its body touches the link, not only its middle.
        let h = size(&st.project.graph, st.project.graph.node(lone).unwrap()).y;
        st.project.graph.node_mut(lone).unwrap().pos = [mid.x - W / 2.0, mid.y - h + 2.0];
        st.nodes.sel = vec![lone];
        assert!(snap_link(&st).is_some_and(|l| l.from == c.layer), "the bottom edge on the link");
    }
    #[test]
    fn an_alt_line_cuts_the_links_it_crosses() {
        let st = Studio::new();
        let obj = st.project.columns[0].obj;
        let c = st.project.graph.chain(obj).unwrap();
        let (a, b) = (st.project.graph.node(c.layer).unwrap().clone(), st.project.graph.node(c.end.unwrap().to).unwrap().clone());
        let mid = out_pos(&a, 0) + (in_pos(&st.project.graph, &b, 0) - out_pos(&a, 0)) * 0.5;
        let cut = cut_links(&st, &[mid - vec2(5.0, 300.0), mid + vec2(5.0, 300.0)]);
        assert!(cut.iter().any(|l| l.from == c.layer), "{cut:?}");
        assert!(cut_links(&st, &[pos2(-9000.0, -9000.0), pos2(-8000.0, -9000.0)]).is_empty());
    }
    /// The layer chosen elsewhere has its node selected; nodes chosen here stay as they are.
    #[test]
    fn the_node_of_the_selected_layer_is_selected() {
        let mut st = Studio::new();
        for _ in 0..2 { st.add_layer(crate::model::LevelKind::Raster) }
        let id = |st: &Studio, c: usize| st.project.graph.chain(st.project.columns[c].obj).unwrap().layer;
        follow(&mut st);
        assert_eq!(st.nodes.sel, [id(&st, 2)]);
        st.select_column(0);
        follow(&mut st);
        assert_eq!(st.nodes.sel, [id(&st, 0)]);
        // Several layers, the active one last.
        st.sheet.layers = [st.project.columns[0].obj, st.project.columns[1].obj].into();
        follow(&mut st);
        assert_eq!(st.nodes.sel, [id(&st, 1), id(&st, 0)]);
        // From the nodes: the timeline follows, and an effect selected with it stays.
        let o = st.project.columns[1].obj;
        let fx = st.project.graph.add_fx(o, Kind::Glow).unwrap();
        st.nodes.sel = vec![fx, id(&st, 1)];
        let n = id(&st, 1);
        select_owner(&mut st, n);
        follow(&mut st);
        assert_eq!((st.col, st.nodes.sel.clone()), (1, vec![fx, n]));
        st.nodes.sel.clear();
        follow(&mut st);
        assert!(st.nodes.sel.is_empty(), "let go in the compositor");
        // The same layer chosen again, alone.
        st.sheet.layers.clear();
        st.select_column(1);
        follow(&mut st);
        assert_eq!(st.nodes.sel, [n]);
    }
    /// Two nodes selected, then Add > Blend.
    #[test]
    fn a_blend_joins_the_two_selected_nodes() {
        let mut st = Studio::new();
        for _ in 0..2 { st.add_layer(crate::model::LevelKind::Raster) }
        let c: Vec<_> = (0..3).map(|i| st.project.graph.chain(st.project.columns[i].obj).unwrap().layer).collect();
        st.nodes.sel = vec![c[2], c[1]];
        assert!(join(&mut st, Kind::Blend, Pos2::ZERO));
        let [b] = st.nodes.sel[..] else { panic!() };
        let g = &st.project.graph;
        assert_eq!((g.source(b, 0).unwrap().from, g.source(b, 1).unwrap().from), (c[1], c[2]), "the lower one is the background");
        let m = g.chain(st.project.columns[0].obj).unwrap().end.unwrap().to;
        assert_eq!(g.slot_links(m).iter().map(|l| l.from).collect::<Vec<_>>(), [c[0], b]);
        assert_eq!(inputs(g, g.node(m).unwrap()), 3, "and a free one");
        st.nodes.sel = vec![m];
        delete(&mut st);
        assert!(st.project.graph.node(m).is_some(), "the merge of the scene stays");
        st.nodes.sel = vec![b];
        delete(&mut st);
        assert_eq!(st.project.graph.slot_links(m).iter().map(|l| l.from).collect::<Vec<_>>(), c, "back as they were");
    }
    /// Moves with the button held, over the nodes shown at their own size round the origin.
    fn drags(st: &mut Studio, moves: &[&[Pos2]]) {
        st.nodes.look(Vec2::ZERO, 1.0);
        let ctx = egui::Context::default();
        let mut t = 0.0;
        let mut run = |st: &mut Studio, events: Vec<egui::Event>| {
            t += 0.05;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(3000.0, 3000.0))), time: Some(t), events, ..Default::default() };
            let _ = ctx.run(input, |ctx| { egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |c| ui(c, st)); });
        };
        let at = |q: Pos2| q + vec2(1500.0, 1500.0);
        let button = |q: Pos2, pressed| egui::Event::PointerButton { pos: at(q), button: PointerButton::Primary, pressed, modifiers: Default::default() };
        run(st, vec![]);
        for path in moves {
            run(st, vec![egui::Event::PointerMoved(at(path[0]))]);
            run(st, vec![button(path[0], true)]);
            for q in &path[1..] { run(st, vec![egui::Event::PointerMoved(at(*q))]) }
            run(st, vec![button(*path.last().unwrap(), false)]);
        }
    }
    fn names(st: &Studio) -> Vec<u32> { st.project.columns.iter().map(|c| c.obj).collect() }
    fn agree(st: &Studio) {
        let obj = |i| match i { crate::groups::Item::Layer(c) => st.project.columns[c].obj, crate::groups::Item::Group(g) => g };
        for g in std::iter::once(None).chain(st.project.groups.iter().map(|g| Some(g.obj))) { assert_eq!(st.project.graph.drawn(g), st.project.items(g).into_iter().map(obj).collect::<Vec<_>>(), "{g:?}") }
    }
    /// A row of the Merge dragged, or a link taken elsewhere in it: the timeline follows.
    #[test]
    fn the_timeline_follows_the_merge() {
        for grouped in [false, true] {
            let mut st = Studio::new();
            for _ in 0..4 { st.add_layer(crate::model::LevelKind::Raster) }
            let o = names(&st);
            let g = grouped.then(|| st.project.add_group(&o[1..3], None));
            let m = st.project.graph.chain(o[0]).unwrap().end.unwrap().to;
            let row = |st: &Studio, i: usize| in_pos(&st.project.graph, st.project.graph.node(m).unwrap(), i);
            st.select_column(0);
            assert!(row(&st, 1).y < row(&st, 0).y, "the bottom layer is the last row");
            // The top row, under the last one.
            let top = st.project.graph.slots(m) - 1;
            let (a, b) = (row(&st, top) + vec2(80.0, 0.0), row(&st, 0) + vec2(80.0, 8.0));
            drags(&mut st, &[&[a, a + vec2(0.0, 10.0), b]]);
            let want = match g { None => vec![o[4], o[0], o[1], o[2], o[3]], Some(_) => vec![o[4], o[0], o[1], o[2], o[3]] };
            assert_eq!(names(&st), want);
            agree(&st);
            assert_eq!(st.project.columns[st.col].obj, o[0], "the same layer stays active");
            // By its dot: the first row's link, dropped on the last row, takes its place.
            let top = st.project.graph.slots(m) - 1;
            // Once it is pulled out, the rows under it come up.
            let (a, b) = (row(&st, top), row(&st, 0) - vec2(0.0, ROW));
            drags(&mut st, &[&[a, a + vec2(-20.0, 10.0), b]]);
            agree(&st);
            assert_eq!(names(&st)[..2], [o[4], o[3]], "{:?} {o:?}", names(&st));
            if let Some(g) = g {
                // In the group, unfolded.
                let id = st.project.graph.chain(g).unwrap().layer;
                st.project.graph.fold(id, true);
                let m = st.project.graph.chain(o[1]).unwrap().end.unwrap().to;
                let row = |i| in_pos(&st.project.graph, st.project.graph.node(m).unwrap(), i) + vec2(80.0, 0.0);
                let (a, b) = (row(1), row(0) + vec2(0.0, 8.0));
                drags(&mut st, &[&[a, a + vec2(0.0, 10.0), b]]);
                agree(&st);
                assert_eq!(st.project.graph.drawn(Some(g)), [o[2], o[1]]);
            }
            crate::node_layout::clear(&st.project.graph).unwrap();
            assert!(!st.project.graph.manual);
        }
    }
    #[test]
    fn a_double_click_or_the_arrow_unfolds_a_group() {
        let mut st = Studio::new();
        for _ in 0..2 { st.add_layer(crate::model::LevelKind::Raster) }
        let o = names(&st);
        let g = st.project.add_group(&o[1..], None);
        let id = st.project.graph.chain(g).unwrap().layer;
        let corner = |st: &Studio| st.project.graph.shown().rect(&st.project.graph, id).unwrap().min;
        let q = corner(&st) + vec2(90.0, 16.0);
        drags(&mut st, &[&[q], &[q]]);
        assert!(st.project.graph.node(id).unwrap().open);
        assert_eq!(st.obj, g);
        let q = corner(&st) + vec2(14.0, 20.0);
        drags(&mut st, &[&[q]]);
        assert!(!st.project.graph.node(id).unwrap().open);
        // Moved by hand, its layers go along.
        let l = st.project.graph.chain(o[1]).unwrap().layer;
        let was = st.project.graph.node(l).unwrap().pos;
        let q = corner(&st) + vec2(90.0, 16.0);
        drags(&mut st, &[&[q, q + vec2(30.0, 0.0), q + vec2(60.0, 40.0)]]);
        let now = st.project.graph.node(l).unwrap().pos;
        assert!(st.project.graph.manual && (now[0] - was[0] - 60.0).abs() < 1.0 && (now[1] - was[1] - 40.0).abs() < 1.0, "{was:?} {now:?}");
        // A layer in a folded group is not deleted or muted in its name.
        st.select_column(1);
        follow(&mut st);
        assert_eq!(st.nodes.sel, [l]);
        mute(&mut st);
        assert!(!st.project.graph.node(l).unwrap().muted);
    }
    /// Unfolding, folding and arranging glide, and end exactly where the nodes are.
    #[test]
    fn nodes_glide_to_their_places() {
        let mut st = Studio::new();
        for _ in 0..2 { st.add_layer(crate::model::LevelKind::Raster) }
        let o = names(&st);
        let g = st.project.add_group(&o[1..], None);
        let id = st.project.graph.chain(g).unwrap().layer;
        let rect = |st: &mut Studio| { let w = pose(st); let r = w.shown(&st.project.graph).rect(&st.project.graph, id).unwrap(); w.give_back(&mut st.project.graph); r };
        let set = |st: &mut Studio, t: f32| st.nodes.glide.as_mut().unwrap().t = t;
        let small = rect(&mut st);
        fold(&mut st, id);
        let big = st.project.graph.shown().rect(&st.project.graph, id).unwrap();
        let kept: Vec<_> = st.project.graph.nodes.iter().map(|n| (n.pos, n.open)).collect();
        assert!((rect(&mut st).min - small.min).length() < 0.1, "from the folded node");
        set(&mut st, 0.3);
        let half = rect(&mut st);
        assert!(half.width() > small.width() + 5.0 && half.width() < big.width() - 5.0);
        assert_eq!(kept, st.project.graph.nodes.iter().map(|n| (n.pos, n.open)).collect::<Vec<_>>(), "the scene itself is in place at once");
        // Folded again on the way: from where it is seen.
        fold(&mut st, id);
        assert!((rect(&mut st).min - half.min).length() < 0.1);
        set(&mut st, 1.0);
        let end = rect(&mut st);
        assert!((end.min - small.min).length() < 0.1 && (end.max - small.max).length() < 0.1, "{end:?} {small:?}");
        // Drawn from start to end, it stops by itself.
        fold(&mut st, id);
        drags(&mut st, &[&[pos2(-1400.0, -1400.0)][..]; 4]);
        assert!(st.nodes.glide.is_none() && st.project.graph.node(id).unwrap().open);
    }
    /// The alpha of a layer in a group, linked outside: the layer stays in the group, which has a
    /// dot for it once folded, and the link can be taken from there.
    #[test]
    fn a_folded_group_keeps_the_links_that_leave_it() {
        for manual in [false, true] {
            let mut st = Studio::new();
            for _ in 0..3 { st.add_layer(crate::model::LevelKind::Raster) }
            let o = names(&st);
            let g = st.project.add_group(&o[1..3], None);
            let (id, l) = (st.project.graph.chain(g).unwrap().layer, st.project.graph.chain(o[1]).unwrap().layer);
            let held = st.project.graph.inside(id);
            let fx = st.project.graph.add_fx(o[3], Kind::Gaussian).unwrap();
            st.project.graph.manual = manual;
            let plain = size(&st.project.graph, st.project.graph.node(id).unwrap()).y;
            assert!(st.project.graph.connect(l, 1, fx, 1));
            assert_eq!(st.project.graph.inside(id), held, "still in the group");
            if !manual { st.project.graph.tidy_nodes() }
            let link = Link { from: l, out: 1, to: fx, input: 1 };
            let end = |st: &Studio| link_ends(&st.project.graph, &st.project.graph.shown(), &link);
            let n = st.project.graph.node(id).unwrap();
            assert_eq!(end(&st).unwrap().0, port_pos(n, 0, true));
            assert_eq!(size(&st.project.graph, n).y, plain + ROW);
            if !manual { crate::node_layout::clear(&st.project.graph).unwrap() }
            // Pulled from the group and dropped on nothing: unlinked.
            let q = end(&st).unwrap().1;
            drags(&mut st, &[&[q, q + vec2(-40.0, 200.0), pos2(-1300.0, 1300.0)]]);
            assert!(!st.project.graph.links.contains(&link));
            assert!(st.project.graph.connect(l, 1, fx, 1));
            // From its dot, to another node.
            let other = add_at(&mut st, Kind::Gaussian, pos2(-900.0, 900.0));
            let (a, b) = (end(&st).unwrap().0, in_pos(&st.project.graph, st.project.graph.node(other).unwrap(), 1));
            drags(&mut st, &[&[a, a + vec2(20.0, 20.0), b]]);
            assert!(st.project.graph.source(other, 1).is_some_and(|s| (s.from, s.out) == (l, 1)));
            // Unfolded, it starts from the layer itself, and slides there from the group's dot.
            let seen = |st: &mut Studio, t: f32| {
                st.nodes.glide.as_mut().unwrap().t = t;
                let w = pose(st);
                let e = w.ends(&st.project.graph, &w.shown(&st.project.graph), &link).unwrap().0;
                w.give_back(&mut st.project.graph);
                e
            };
            let dot = end(&st).unwrap().0;
            fold(&mut st, id);
            let layer = end(&st).unwrap().0;
            assert_eq!(layer, out_pos(st.project.graph.node(l).unwrap(), 1));
            assert!(seen(&mut st, 0.0).distance(dot) < 0.1 && seen(&mut st, 1.0).distance(layer) < 0.1);
            let half = seen(&mut st, 0.3);
            assert!(half.distance(dot) > 5.0 && half.distance(layer) > 5.0);
            st.nodes.glide = None;
            fold(&mut st, id);
            let dot = end(&st).unwrap().0;
            assert!(seen(&mut st, 0.0).distance(layer) < 0.1 && seen(&mut st, 1.0).distance(dot) < 0.1);
            fold(&mut st, id);
            assert!(!manual || st.project.graph.shown().frame(id).is_some_and(|f| f.inside.contains(&l)));
        }
    }
    #[test]
    fn a_frame_is_sized_by_its_corners_and_the_view_stays() {
        let mut st = Studio::new();
        for _ in 0..3 { st.add_layer(crate::model::LevelKind::Raster) }
        let o = names(&st);
        let g = st.project.add_group(&o[1..3], None);
        let id = st.project.graph.chain(g).unwrap().layer;
        st.nodes.look(vec2(3.0, 4.0), 0.9);
        fold(&mut st, id);
        assert!(!st.nodes.home && st.nodes.view() == (vec2(3.0, 4.0), 0.9), "unfolding leaves the view alone");
        let rect = |st: &Studio| st.project.graph.shown().rect(&st.project.graph, id).unwrap();
        for (left, top) in [(true, true), (false, true), (true, false), (false, false)] {
            let was = rect(&st);
            let out = vec2(if left { -60.0 } else { 60.0 }, if top { -40.0 } else { 40.0 });
            let q = corner(was, left, top);
            drags(&mut st, &[&[q, q + out * 0.5, q + out]]);
            let now = rect(&st);
            assert!((now.size() - was.size() - vec2(60.0, 40.0)).length() < 0.5, "{was:?} {now:?}");
            crate::node_layout::clear(&st.project.graph).unwrap();
            // Drawn in as far as it goes, it still holds its nodes.
            let q = corner(now, left, top);
            drags(&mut st, &[&[q, q - out * 5.0, q - out * 20.0]]);
            assert!(rect(&st).width() <= was.width() && rect(&st).height() <= was.height());
            crate::node_layout::clear(&st.project.graph).unwrap();
            for id in &st.project.graph.shown().frame(id).unwrap().inside { assert!(rect(&st).shrink(8.0).contains_rect(st.project.graph.shown().rect(&st.project.graph, *id).unwrap())) }
        }
    }
    #[test]
    fn with_the_grid_nodes_go_from_dot_to_dot() {
        let mut st = Studio::new();
        st.add_layer(crate::model::LevelKind::Raster);
        let id = add_at(&mut st, Kind::Gaussian, pos2(-600.0, 300.0));
        let place = |st: &Studio| { let n = st.project.graph.node(id).unwrap(); pos2(n.pos[0], n.pos[1]) };
        st.prefs.node_grid = true;
        let q = place(&st) + vec2(80.0, 12.0);
        let from = place(&st);
        drags(&mut st, &[&[q, q + vec2(7.0, 5.0), q + vec2(30.0, 9.0), q + vec2(61.0, 40.0)]]);
        let p = place(&st);
        assert!((p.x / GRID).fract().abs() < 1e-3 && (p.y / GRID).fract().abs() < 1e-3, "{p:?}");
        assert!((p - from - vec2(61.0, 40.0)).abs().max_elem() <= GRID / 2.0 + 0.1, "{from:?} {p:?}");
        st.prefs.node_grid = false;
        let q = p + vec2(80.0, 12.0);
        drags(&mut st, &[&[q, q + vec2(10.0, 5.0)]]);
        assert!((place(&st) - p - vec2(10.0, 5.0)).length() < 0.1);
    }
}

//! Where the nodes sit, and how groups fold in the compositor.
//!
//! A folded group is one node; unfolded, a frame round what feeds it. Until a node is moved by
//! hand, all of them are put in order after each change: what goes into a merge stands on its
//! left in the order of the timeline, lined up on the right so that links never pass over a node.
use crate::node_editor::{size, in_pos, HEAD, ROW, W};
use crate::node_fx::{Graph, Kind};
use eframe::egui::{pos2, vec2, Pos2, Rect, Vec2};
use std::collections::{HashMap, HashSet};
use Kind::*;

const GAP: f32 = 18.0;
/// Room for links: into a merge, and into any other node.
const FAN: f32 = 72.0;
const NEXT: f32 = 44.0;
/// Header of an unfolded group, and the room round what it holds.
pub const BAR: f32 = 42.0;
const PAD: Vec2 = vec2(36.0, 32.0);
const EXIT: f32 = 52.0;
/// How far each side of a frame can be drawn in.
const TIGHT: [f32; 4] = [-24.0, -20.0, -28.0, -20.0];
const EMPTY: Vec2 = vec2(W + 120.0, BAR + 60.0);

/// An unfolded group: its node, what is in it, and where its picture comes out.
#[derive(Clone)]
pub struct Frame { pub group: u32, pub rect: Rect, pub inside: Vec<u32>, pub exit: Pos2 }
/// What the compositor shows: nodes of folded groups are hidden; frames, the outer ones first.
#[derive(Default)]
pub struct Shown { pub hidden: HashSet<u32>, pub frames: Vec<Frame>,
    /// Sockets of nodes in folded groups that are linked outside, on the node of their group.
    pub ports: Vec<(Port, Pos2)>,
    /// Folded groups, with what they hold.
    pub folded: Vec<(u32, Vec<u32>)>,
}
/// A socket of a node in a group: an output linked to a node outside, or an input fed by one.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Port { pub node: u32, pub socket: usize, pub out: bool }
impl Shown {
    pub fn frame(&self, id: u32) -> Option<&Frame> { self.frames.iter().find(|f| f.group == id) }
    /// The place a node takes on the page, a frame for an unfolded group.
    pub fn rect(&self, g: &Graph, id: u32) -> Option<Rect> { match self.frame(id) { Some(f) => Some(f.rect), None => g.node(id).map(|n| body(g, n)) } }
    fn port(&self, node: u32, socket: usize, out: bool) -> Option<Pos2> { self.ports.iter().find(|p| p.0 == Port { node, socket, out }).map(|p| p.1) }
    /// The visible node of the folded group a node is in.
    pub fn holder(&self, id: u32) -> Option<u32> { self.folded.iter().find(|f| f.1.contains(&id)).map(|f| f.0) }
    /// Where an output shows, on the node of its folded group too.
    pub fn out_end(&self, g: &Graph, id: u32, i: usize) -> Option<Pos2> { if self.hidden.contains(&id) { self.port(id, i, true) } else { self.out_pos(g, id, i) } }
    pub fn in_end(&self, g: &Graph, id: u32, i: usize) -> Option<Pos2> { if self.hidden.contains(&id) { self.port(id, i, false) } else { self.in_pos(g, id, i) } }
    pub fn out_pos(&self, g: &Graph, id: u32, i: usize) -> Option<Pos2> { match self.frame(id) { Some(f) => Some(f.exit), None => g.node(id).map(|n| crate::node_editor::out_pos(n, i)) } }
    pub fn in_pos(&self, g: &Graph, id: u32, i: usize) -> Option<Pos2> { match self.frame(id) { Some(f) => Some(f.exit), None => g.node(id).map(|n| in_pos(g, n, i)) } }
}
fn body(g: &Graph, n: &crate::node_fx::Node) -> Rect { Rect::from_min_size(pos2(n.pos[0], n.pos[1]), size(g, n)) }
fn around(content: Option<Rect>, corner: Pos2, room: [f32; 4]) -> Rect {
    let [l, t, r, b] = room;
    match content {
        Some(c) => {
            let r = Rect::from_min_max(c.min - PAD - vec2(l, BAR + t), c.max + vec2(EXIT + r, PAD.y + b));
            Rect::from_min_max(pos2(r.min.x.min(r.max.x - EMPTY.x), r.min.y), r.max)
        }
        None => Rect::from_min_size(corner + vec2(W - EMPTY.x, 0.0), EMPTY + vec2((l + r).max(0.0), (t + b).max(0.0))),
    }
}

/// Nodes placed together: the last one gives its picture at `port`.
struct Unit { at: Vec<(u32, Pos2)>, rect: Rect, port: Pos2 }
impl Unit {
    fn shift(&mut self, d: Vec2) { for a in &mut self.at { a.1 += d } self.rect = self.rect.translate(d); self.port += d }
}

impl Graph {
    /// What is in the group of node `id`: its layers and all that is between them and it. They can
    /// be linked outside too, as the alpha of a layer used as a mask there.
    pub fn inside(&self, id: u32) -> Vec<u32> {
        let mut up: HashSet<u32> = HashSet::new();
        let mut todo = vec![id];
        while let Some(i) = todo.pop() { for l in self.links.iter().filter(|l| l.to == i) { if up.insert(l.from) { todo.push(l.from) } } }
        loop {
            let out: Vec<u32> = up.iter().copied().filter(|n| self.links.iter().any(|l| l.from == *n && l.to != id && !up.contains(&l.to)) && !self.at_home(*n, &|to| to == id || up.contains(&to))).collect();
            if out.is_empty() { break }
            for n in out { up.remove(&n); }
        }
        self.nodes.iter().map(|n| n.id).filter(|n| up.contains(n)).collect()
    }
    /// A node linked in a group and outside it is in the group when its picture is mixed there.
    fn at_home(&self, id: u32, within: &dyn Fn(u32) -> bool) -> bool {
        let Some(n) = self.node(id) else { return false };
        if matches!(n.kind, Layer | Group) { return self.chain(n.obj).and_then(|c| c.end).is_some_and(|l| within(l.to)) }
        let pictures: Vec<_> = self.links.iter().filter(|l| l.from == id && l.out == 0 && self.in_type(l.to, l.input) == Some(crate::node_fx::Sock::Image)).collect();
        let merged = pictures.iter().any(|l| self.node(l.to).is_some_and(|n| n.kind == Merge));
        !pictures.is_empty() && pictures.iter().filter(|l| !merged || self.node(l.to).is_some_and(|n| n.kind == Merge)).all(|l| within(l.to))
    }
    /// What links a group to nodes outside, but for its own picture: the outputs first.
    pub fn ports(&self, id: u32) -> Vec<Port> {
        let v = self.inside(id);
        let mut out: Vec<Port> = vec![];
        for l in &self.links {
            let p = match (v.contains(&l.from), v.contains(&l.to)) {
                (true, false) if l.to != id => Port { node: l.from, socket: l.out, out: true },
                (false, true) => Port { node: l.to, socket: l.input, out: false },
                _ => continue,
            };
            if !out.contains(&p) { out.push(p) }
        }
        out.sort_by_key(|p| (!p.out, p.node, p.socket));
        out
    }
    /// Links that go in or out of a group on their own. They do not place the nodes.
    fn crossing(&self) -> Vec<crate::node_fx::Link> {
        let groups: Vec<(u32, Vec<u32>)> = self.nodes.iter().filter(|n| n.kind == Group).map(|n| (n.id, self.inside(n.id))).collect();
        self.links.iter().copied().filter(|l| groups.iter().any(|(g, v)| l.to != *g && v.contains(&l.from) != v.contains(&l.to))).collect()
    }
    /// The frame of an unfolded group, pulled by a corner (its left or right, its top or bottom)
    /// by `d`, from the room it had. It never goes over what it holds.
    pub fn stretch(&mut self, id: u32, was: [f32; 4], left: bool, top: bool, d: Vec2) {
        let Some(n) = self.node_mut(id) else { return };
        let (x, y) = (if left { 0 } else { 2 }, if top { 1 } else { 3 });
        n.room[x] = (was[x] + if left { -d.x } else { d.x }).clamp(TIGHT[x], 4000.0);
        n.room[y] = (was[y] + if top { -d.y } else { d.y }).clamp(TIGHT[y], 4000.0);
    }
    /// Once a frame has its new size, the other nodes make way; the frame stays where it is.
    pub fn settle_frame(&mut self, id: u32) {
        let Some(was) = self.shown().rect(self, id) else { return };
        if let Some(n) = self.node_mut(id) { n.pos = [was.max.x - W, was.min.y] }
        if self.manual { return }
        self.tidy_nodes();
        let Some(now) = self.shown().rect(self, id) else { return };
        let all: Vec<u32> = self.nodes.iter().map(|n| n.id).collect();
        self.slide(&all, was.min - now.min);
    }
    pub fn shown(&self) -> Shown { self.shown_as(None) }
    /// The same, with the frame of a group on its way between folded and unfolded given.
    pub fn shown_as(&self, moving: Option<(u32, Rect, Pos2)>) -> Shown {
        let mut s = Shown::default();
        let mut open = vec![];
        for n in self.nodes.iter().filter(|n| n.kind == Group) {
            let v = self.inside(n.id);
            if n.open { open.push((n.id, v)) } else { s.hidden.extend(v.iter().copied()); s.folded.push((n.id, v)) }
        }
        open.retain(|o| !s.hidden.contains(&o.0));
        s.folded.retain(|o| !s.hidden.contains(&o.0));
        for (id, _) in &s.folded {
            let Some(n) = self.node(*id) else { continue };
            for (i, p) in self.ports(*id).into_iter().enumerate() { s.ports.push((p, crate::node_editor::port_pos(n, i, p.out))) }
        }
        // The inner frames first: the outer ones go round them.
        open.sort_by_key(|o| o.1.len());
        for (group, inside) in open {
            let Some(n) = self.node(group) else { continue };
            let c = inside.iter().filter(|i| !s.hidden.contains(i)).filter_map(|i| s.rect(self, *i)).reduce(|a, b| a.union(b));
            let rect = around(c, pos2(n.pos[0], n.pos[1]), n.room);
            let y = self.source(group, 0).and_then(|l| s.out_pos(self, l.from, l.out)).map_or(rect.min.y + BAR + 24.0, |q| q.y);
            let (rect, exit) = match moving { Some(m) if m.0 == group => (m.1, m.2), _ => (rect, pos2(rect.max.x, y)) };
            s.frames.push(Frame { group, rect, inside, exit });
        }
        s.frames.reverse();
        s
    }
    /// Move a node, and with a group all it holds.
    pub fn carry(&mut self, ids: &[u32], d: Vec2) {
        let mut all: HashSet<u32> = ids.iter().copied().collect();
        for id in ids { if self.node(*id).is_some_and(|n| n.kind == Group) { all.extend(self.inside(*id)) } }
        for n in self.nodes.iter_mut().filter(|n| all.contains(&n.id)) { n.pos[0] += d.x; n.pos[1] += d.y }
    }
    /// Fold or unfold a group in place: its top right corner stays where it is.
    pub fn fold(&mut self, id: u32, open: bool) {
        let Some(n) = self.node(id).filter(|n| n.kind == Group && n.open != open) else { return };
        let was = self.shown().rect(self, id).unwrap_or(body(self, n));
        if let Some(n) = self.node_mut(id) { n.open = open; n.pos = [was.max.x - W, was.min.y] }
        if !self.manual { self.tidy_nodes(); }
        let now = self.shown().rect(self, id).unwrap_or(was);
        let d = was.right_top() - now.right_top();
        if !self.manual { let all: Vec<u32> = self.nodes.iter().map(|n| n.id).collect(); self.slide(&all, d); return }
        let inside = self.inside(id);
        self.slide(&inside, d);
        if !open { return self.pull(id, &inside, was.max.y, now.height() - was.height()) }
        // What is under it, or in the way, goes down.
        self.pull(id, &inside, was.max.y, now.height() - was.height());
        let now = now.translate(d);
        let s = self.shown();
        let under: Vec<u32> = self.nodes.iter().map(|n| n.id).filter(|n| *n != id && !inside.contains(n) && !s.hidden.contains(n) && s.frame(*n).is_none() && s.rect(self, *n).is_some_and(|r| r.intersects(now.shrink(1.0)))).collect();
        self.carry(&under, vec2(0.0, now.height() - was.height()));
    }
    fn slide(&mut self, ids: &[u32], d: Vec2) { for n in self.nodes.iter_mut().filter(|n| ids.contains(&n.id)) { n.pos[0] += d.x; n.pos[1] += d.y } }
    /// Everything below `y` but a group and what it holds, up or down.
    fn pull(&mut self, id: u32, inside: &[u32], y: f32, d: f32) {
        for n in self.nodes.iter_mut().filter(|n| n.id != id && !inside.contains(&n.id) && n.pos[1] >= y - 1.0) { n.pos[1] += d }
    }
    /// Every node in its place. The output stays where it is.
    pub fn tidy_nodes(&mut self) {
        let Some(out) = self.output() else { return };
        let mut seen = HashSet::new();
        let across = self.crossing();
        let Some(mut main) = self.unit(out, &mut seen, &across) else { return };
        if let (Some(n), Some(at)) = (self.node(out), main.at.iter().find(|a| a.0 == out).map(|a| a.1)) { main.shift(pos2(n.pos[0], n.pos[1]) - at) }
        // What does not reach the output stays put, unless it is in the way.
        let mut free = vec![];
        let mut y = main.rect.max.y + 60.0;
        let ends: Vec<u32> = self.nodes.iter().map(|n| n.id).filter(|n| !self.links.iter().any(|l| l.from == *n)).chain(self.nodes.iter().map(|n| n.id)).collect();
        for id in ends {
            if seen.contains(&id) || self.hidden_in(id, &seen) { continue }
            let Some(mut u) = self.unit(id, &mut seen, &across) else { continue };
            if let (Some(n), Some(at)) = (self.node(id), u.at.iter().find(|a| a.0 == id).map(|a| a.1)) { u.shift(pos2(n.pos[0], n.pos[1]) - at) }
            if u.rect.intersects(main.rect) { u.shift(pos2(main.rect.min.x, y) - u.rect.min); y = u.rect.max.y + GAP }
            free.push(u);
        }
        let at: HashMap<u32, Pos2> = std::iter::once(main).chain(free).flat_map(|u| u.at).collect();
        for n in &mut self.nodes { if let Some(p) = at.get(&n.id) { n.pos = [p.x, p.y] } }
        // In folded groups too, ready for when they unfold.
        let folded: Vec<u32> = self.nodes.iter().filter(|n| n.kind == Group && !n.open).map(|n| n.id).collect();
        for id in folded {
            let Some(mut u) = self.source(id, 0).and_then(|l| self.unit(l.from, &mut HashSet::new(), &across)) else { continue };
            let inside = self.inside(id);
            let Some(n) = self.node(id) else { continue };
            let corner = pos2(n.pos[0], n.pos[1]);
            u.shift(corner + vec2(W, 0.0) - around(Some(u.rect), corner, n.room).right_top());
            for (i, p) in u.at { if inside.contains(&i) { if let Some(n) = self.node_mut(i) { n.pos = [p.x, p.y] } } }
        }
    }
    fn hidden_in(&self, id: u32, seen: &HashSet<u32>) -> bool { self.nodes.iter().any(|n| n.kind == Group && !n.open && (seen.contains(&n.id) || n.id != id) && self.inside(n.id).contains(&id)) }
    /// A node with all that feeds it on its left, but for what is placed already.
    fn unit(&self, id: u32, seen: &mut HashSet<u32>, across: &[crate::node_fx::Link]) -> Option<Unit> {
        let n = self.node(id)?;
        if !seen.insert(id) { return None }
        let own = size(self, n);
        if n.kind == Group {
            if !n.open { return Some(Unit { at: vec![(id, Pos2::ZERO)], rect: Rect::from_min_size(Pos2::ZERO, own), port: pos2(W, HEAD + ROW / 2.0) }) }
            let mut u = self.source(id, 0).and_then(|l| self.unit(l.from, seen, across)).unwrap_or(Unit { at: vec![], rect: Rect::NOTHING, port: pos2(0.0, BAR + 24.0) });
            u.rect = around((!u.at.is_empty()).then_some(u.rect), Pos2::ZERO, n.room);
            u.port.x = u.rect.max.x;
            u.at.push((id, pos2(u.rect.max.x - W, u.rect.min.y)));
            return Some(u);
        }
        let mut links: Vec<_> = self.links.iter().copied().filter(|l| l.to == id && !across.contains(l)).collect();
        links.sort_by_key(|l| l.input);
        if n.kind == Merge { links.reverse() }
        let mut at = vec![];
        let (mut y, mut left, mut first) = (0.0, 0.0f32, None);
        let mut many = 0;
        for l in links {
            let Some(mut u) = self.unit(l.from, seen, across) else { continue };
            u.shift(vec2(-u.port.x, y - u.rect.min.y));
            y = u.rect.max.y + GAP;
            left = left.min(u.rect.min.x);
            first.get_or_insert(u.port.y);
            many += 1;
            at.extend(u.at);
        }
        let Some(first) = first else { return Some(Unit { at: vec![(id, Pos2::ZERO)], rect: Rect::from_min_size(Pos2::ZERO, own), port: pos2(W, HEAD + ROW / 2.0) }) };
        let top = if n.kind == Merge && many > 1 { (y - GAP - own.y) / 2.0 } else { first - HEAD - ROW / 2.0 };
        let p = pos2(if n.kind == Merge { FAN } else { NEXT }, top);
        at.push((id, p));
        let rect = Rect::from_min_max(pos2(left, top.min(0.0)), pos2(p.x + W, (y - GAP).max(top + own.y)));
        Some(Unit { at, rect, port: p + vec2(W, HEAD + ROW / 2.0) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// No node, nor frame, lies on another it does not hold.
    pub fn clear(g: &Graph) -> Result<(), String> {
        let s = g.shown();
        let ids: Vec<u32> = g.nodes.iter().map(|n| n.id).filter(|n| !s.hidden.contains(n)).collect();
        for (i, a) in ids.iter().enumerate() {
            for b in &ids[i + 1..] {
                let holds = |x: u32, y: u32| s.frame(x).is_some_and(|f| f.inside.contains(&y));
                let (ra, rb) = (s.rect(g, *a).unwrap(), s.rect(g, *b).unwrap());
                if !holds(*a, *b) && !holds(*b, *a) && ra.shrink(1.0).intersects(rb) { return Err(format!("{:?} {a} on {:?} {b}: {ra:?} {rb:?}", g.node(*a).unwrap().kind, g.node(*b).unwrap().kind)) }
                if holds(*a, *b) && !ra.contains_rect(rb) || holds(*b, *a) && !rb.contains_rect(ra) { return Err(format!("{a} and {b}: out of the frame")) }
            }
        }
        Ok(())
    }
    fn scene() -> (crate::model::Project, Vec<u32>, u32) {
        let mut p = crate::model::Project::new();
        for _ in 0..5 { p.add_column(crate::model::LevelKind::Vector); }
        let o: Vec<u32> = p.columns.iter().map(|c| c.obj).collect();
        let g = p.add_group(&o[1..4], None);
        (p, o, g)
    }
    #[test]
    fn a_group_unfolds_in_place_and_folds_back() {
        for manual in [false, true] {
            let (mut p, o, g) = scene();
            p.graph.add_fx(o[2], Shadow);
            p.graph.add_fx(g, Gaussian);
            let id = p.graph.chain(g).unwrap().layer;
            p.graph.manual = manual;
            clear(&p.graph).unwrap();
            let was: Vec<_> = p.graph.nodes.iter().map(|n| n.pos).collect();
            assert_eq!(p.graph.shown().hidden.len(), 5, "three layers, an effect and their merge");
            let corner = p.graph.shown().rect(&p.graph, id).unwrap().right_top();
            p.graph.fold(id, true);
            let s = p.graph.shown();
            assert!(s.hidden.is_empty() && s.frames.len() == 1);
            assert!((s.frames[0].rect.right_top() - corner).length() < 0.1, "in place");
            clear(&p.graph).unwrap();
            p.graph.fold(id, false);
            for (n, w) in p.graph.nodes.iter().zip(&was) { assert!((n.pos[0] - w[0]).abs() + (n.pos[1] - w[1]).abs() < 0.5, "{:?} back where it was", n.kind) }
        }
    }
    /// From top to bottom, what goes into a merge is in the order of the timeline.
    #[test]
    fn nodes_stand_in_the_order_of_the_timeline() {
        let (mut p, o, g) = scene();
        let inner = p.add_group(&o[1..3], None);
        let check = |p: &crate::model::Project| {
            clear(&p.graph).unwrap();
            let y = |o: u32| p.graph.node(p.graph.chain(o).unwrap().layer).unwrap().pos[1];
            for parent in [None, Some(g), Some(inner)] {
                let v: Vec<f32> = p.items(parent).into_iter().map(|i| y(match i { crate::groups::Item::Layer(c) => p.columns[c].obj, crate::groups::Item::Group(g) => g })).collect();
                assert!(v.windows(2).all(|w| w[1] < w[0]), "{parent:?} {v:?}");
            }
        };
        check(&p);
        for x in [inner, g] { let id = p.graph.chain(x).unwrap().layer; p.graph.fold(id, true); check(&p) }
        p.arrange(&[o[4]], 0, None);
        check(&p);
        p.nudge(o[3], false);
        check(&p);
        // Placed by hand, they keep their places but trade them.
        p.graph.manual = true;
        p.arrange(&[o[0]], 6, None);
        let y = |o: u32| p.graph.node(p.graph.chain(o).unwrap().layer).unwrap().pos[1];
        assert!(y(o[0]) < y(o[5]) && y(o[5]) < y(g));
    }
}
#[cfg(test)]
pub use tests::clear;

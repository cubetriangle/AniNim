//! How layers are put together in the node graph.
//!
//! Each layer node carries its own blend mode, and the layers of the scene (or of a group) all go
//! into one Merge, bottom first, which takes as many as there are. A Blend node joins two pictures
//! by hand: its result keeps the mode of what is on its Background. With nothing on its Background
//! it only masks and fades what goes through it.
use crate::node_fx::{Chain, Graph, Kind, Link, Sock};
use eframe::egui::vec2;
use std::collections::{HashMap, HashSet};
use Kind::*;

/// Room from the left edge of a node to that of the next one.
const STEP: f32 = 250.0;
/// Room from the top of a layer's node to that of the next one.
const ROWS: f32 = 140.0;

/// What a slot of a merge holds: where its image comes from, the layers and groups in it bottom
/// first, and the nodes that join them.
struct Unit { src: (u32, usize), items: Vec<u32>, nodes: Vec<u32> }
/// Where something without a layer of its own sits: at the bottom of a stack, or after an item.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Spot { Bottom(Option<u32>), After(u32) }
#[derive(Clone, Copy)]
enum Part { Slot(u32, usize), /** Effects over all that is below: the first and the last. */ Over(u32, u32) }

impl Graph {
    fn kind(&self, id: u32) -> Option<Kind> { self.node(id).map(|n| n.kind) }
    /// An effect: one image in, one image out.
    pub fn plain_fx(&self, id: u32) -> bool {
        self.kind(id).is_some_and(|k| {
            let s = k.spec();
            !matches!(k, Blend | MaskMix | Group | Output) && s.inputs.first().is_some_and(|i| i.1 == Sock::Image) && s.outputs.first().is_some_and(|o| o.1 == Sock::Image)
        })
    }
    /// How many pictures go into a merge.
    pub fn slots(&self, id: u32) -> usize { self.links.iter().filter(|l| l.to == id).count() }
    /// The links into a merge, bottom first.
    pub fn slot_links(&self, id: u32) -> Vec<Link> {
        let mut v: Vec<Link> = self.links.iter().copied().filter(|l| l.to == id).collect();
        v.sort_by_key(|l| l.input);
        v
    }
    /// The layer or group whose blend mode the picture of node `from` takes in a merge.
    pub fn carrier(&self, from: u32) -> Option<u32> {
        let mut id = from;
        for _ in 0..=self.nodes.len() {
            id = match self.kind(id)? {
                Layer | Group => return Some(id),
                Blend => self.source(id, 0).or_else(|| self.source(id, 1))?.from,
                MaskMix => self.source(id, 0)?.from,
                _ if self.plain_fx(id) => self.source(id, 0)?.from,
                _ => return None,
            };
        }
        None
    }
    /// The mode a picture is laid with in a merge.
    pub fn link_mode(&self, l: &Link) -> usize { self.modes.get(&(l.to, l.input)).copied().unwrap_or_else(|| self.slot_mode(l.from)) }
    pub fn slot_mode(&self, from: u32) -> usize { self.carrier(from).and_then(|c| self.node(c)).map_or(0, |n| n.blend) }

    /// Take links away. Merges close the gap.
    pub fn unlink(&mut self, gone: impl Fn(&Link) -> bool) {
        self.links.retain(|l| !gone(l));
        self.compact();
    }
    fn compact(&mut self) {
        let merges: Vec<u32> = self.nodes.iter().filter(|n| n.kind == Merge).map(|n| n.id).collect();
        for m in merges {
            for (i, l) in self.slot_links(m).into_iter().enumerate() {
                if l.input != i { if let Some(x) = self.links.iter_mut().find(|x| **x == l) { x.input = i } }
            }
        }
    }
    /// Put a picture in a merge, at `at` or on top. Already there, it moves.
    pub(crate) fn slot_in(&mut self, from: u32, out: usize, to: u32, at: usize) {
        self.unlink(|l| l.to == to && l.from == from && l.out == out);
        let at = at.min(self.slots(to));
        for l in self.links.iter_mut().filter(|l| l.to == to && l.input >= at) { l.input += 1 }
        self.links.push(Link { from, out, to, input: at });
    }
    /// Take a node out of its links; what fed it now feeds what it fed. What a Blend or a Merge
    /// joined goes back, whole, into the merge it was in.
    pub fn extract(&mut self, id: u32) {
        let joins = match self.kind(id) { Some(Merge) => self.slots(id), Some(Blend | MaskMix) => 2, _ => 0 };
        let ups: Vec<Link> = if joins > 0 { (0..joins).filter_map(|i| self.source(id, i)).collect() } else {
            self.source(id, 0).or_else(|| self.source(id, 1)).filter(|l| self.out_type(l.from, l.out) != Some(Sock::Value)).into_iter().collect()
        };
        let mut down: Vec<Link> = self.links.iter().copied().filter(|l| l.from == id).collect();
        down.sort_by_key(|l| l.input);
        self.unlink(|l| l.from == id || l.to == id);
        for d in down {
            if self.kind(d.to) == Some(Merge) { for (i, u) in ups.iter().enumerate() { self.connect(u.from, u.out, d.to, (d.input + i).min(self.slots(d.to))); } }
            else if let Some(u) = ups.first() { self.connect(u.from, u.out, d.to, d.input); }
        }
    }
    /// Whether deleting the node leaves everything it joins in the picture.
    pub fn removable(&self, id: u32) -> bool {
        self.kind(id) != Some(Merge) || self.slots(id) < 2 || self.links.iter().filter(|l| l.from == id).all(|l| self.kind(l.to) == Some(Merge))
    }

    // ------------------------------------------------------------ layers and groups

    /// The merge the layers of the scene go into; made when there is none.
    fn main_merge(&mut self) -> Option<u32> {
        let out = self.output()?;
        let mut to = out;
        while let Some(l) = self.source(to, 0) {
            if self.kind(l.from) == Some(Merge) { return Some(l.from) }
            if !self.plain_fx(l.from) || to == l.from { break }
            to = l.from;
        }
        let at = self.source(out, 0).and_then(|l| self.node(l.from)).map_or([STEP + 20.0, 0.0], |n| [n.pos[0] + STEP, n.pos[1]]);
        let m = self.add(Merge, at);
        if let Some(l) = self.source(out, 0) { self.connect(l.from, l.out, m, 0); }
        self.connect(m, 0, out, 0);
        Some(m)
    }
    /// Above the nodes of the other layers, as the layer is in the timeline.
    fn free_row(&self) -> [f32; 2] {
        let s = self.shown();
        let rows: Vec<_> = self.nodes.iter().filter(|n| matches!(n.kind, Layer | Group) && !s.hidden.contains(&n.id)).collect();
        let y = rows.iter().map(|n| n.pos[1]).fold(f32::MAX, f32::min);
        let x = rows.iter().filter(|n| n.kind == Layer).map(|n| n.pos[0]).fold(f32::MAX, f32::min);
        [if x == f32::MAX { 0.0 } else { x }, if y == f32::MAX { 0.0 } else { y - ROWS }]
    }
    /// Nodes in order after a change, those in `ids` having come in.
    fn placed(&mut self, ids: &[u32]) {
        if !self.manual { return self.tidy_nodes() }
        for id in ids {
            let moved = self.make_room(*id);
            self.spread(&[&[*id], &moved[..]].concat());
        }
    }
    pub fn add_layer(&mut self, obj: u32) {
        let at = self.free_row();
        let l = self.add(Layer, at);
        if let Some(n) = self.node_mut(l) { n.obj = obj }
        if let Some(m) = self.main_merge() { let top = self.slots(m); self.connect(l, 0, m, top); self.placed(&[l]); }
    }
    /// The node of a new group. `restack` links it and gives it its place.
    pub fn add_group(&mut self, obj: u32) {
        let at = self.free_row();
        let g = self.add(Group, at);
        if let Some(n) = self.node_mut(g) { n.obj = obj }
    }
    pub fn remove_layer(&mut self, obj: u32) {
        let Some(c) = self.chain(obj) else { return };
        // What a Blend joined it with stays.
        if let Some(b) = c.blend { self.remove(b) }
        // A group's own merge, and the effects between the two.
        let mut gone = vec![c.layer];
        gone.extend(&c.fx);
        if self.kind(c.layer) == Some(Group) {
            let mut at = c.layer;
            while let Some(l) = self.source(at, 0) {
                let empty = self.kind(l.from) == Some(Merge) && self.slots(l.from) == 0;
                if !empty && !self.plain_fx(l.from) { break }
                gone.push(l.from);
                at = l.from;
            }
        }
        self.unlink(|l| gone.contains(&l.from) || gone.contains(&l.to));
        self.nodes.retain(|n| !gone.contains(&n.id));
        self.placed(&[]);
    }
    /// Push what a node feeds to the right, as far as needed. Gives what moved.
    fn make_room(&mut self, id: u32) -> Vec<u32> {
        let mut moved = vec![];
        let mut todo = vec![id];
        let mut left = self.nodes.len() * 8;
        while let Some(id) = todo.pop() {
            if left == 0 { break }
            left -= 1;
            let s = self.shown();
            if s.hidden.contains(&id) { continue }
            let Some(x) = s.rect(self, id).map(|r| r.max.x + STEP - crate::node_editor::W) else { continue };
            for to in self.links.iter().filter(|l| l.from == id).map(|l| l.to).collect::<Vec<_>>() {
                // The frame of a group follows what is in it.
                if s.frame(to).is_some() { if self.source(to, 0).is_some_and(|l| l.from == id) { todo.push(to) } continue }
                if let Some(d) = self.node(to).map(|n| x - n.pos[0]).filter(|d| *d > 0.5) { self.carry(&[to], vec2(d, 0.0)); todo.push(to); moved.push(to) }
            }
        }
        moved
    }
    /// Push to the right the merges and effects that lie under others, `ids` staying where they are.
    fn spread(&mut self, ids: &[u32]) {
        let mut todo = ids.to_vec();
        let mut left = self.nodes.len() * 8;
        while let Some(id) = todo.pop() {
            if left == 0 { break }
            left -= 1;
            let s = self.shown();
            let Some(a) = s.rect(self, id).filter(|_| !s.hidden.contains(&id)) else { continue };
            let holds = |a: u32, b: u32| s.frame(a).is_some_and(|f| f.inside.contains(&b));
            let under: Vec<u32> = self.nodes.iter()
                .filter(|n| n.id != id && n.kind != Layer && !s.hidden.contains(&n.id) && !holds(id, n.id) && !holds(n.id, id) && s.rect(self, n.id).is_some_and(|r| r.intersects(a.shrink(1.0))))
                .map(|n| n.id).collect();
            for u in under {
                // What feeds a node never goes past it.
                if self.reaches(u, id) { continue }
                if let Some(r) = self.shown().rect(self, u) { self.carry(&[u], vec2(a.min.x + STEP - r.min.x, 0.0)) }
                todo.push(u);
                todo.extend(self.make_room(u));
            }
        }
    }
    /// Follow a layer's image downstream: its effects, then where it joins the others.
    pub fn chain(&self, obj: u32) -> Option<Chain> {
        let layer = self.nodes.iter().find(|n| matches!(n.kind, Layer | Group) && n.obj == obj)?.id;
        let mut c = Chain { layer, fx: vec![], blend: None, end: None };
        let mut cur = layer;
        for _ in 0..=self.nodes.len() {
            let mut next = None;
            for l in self.links.iter().filter(|l| l.from == cur && l.out == 0) {
                match (self.kind(l.to), l.input) {
                    (Some(Merge), _) => { c.end = Some(*l); return Some(c) }
                    (Some(Blend), 1) if self.source(l.to, 0).is_some() => { (c.end, c.blend) = (Some(*l), Some(l.to)); return Some(c) }
                    (Some(Blend), 1) => { next = Some(l.to); break }
                    // Joined in some other way, unless a later link says better.
                    (Some(Blend | MaskMix), 0 | 1) | (Some(Output | Group), 0) => { c.end.get_or_insert(*l); }
                    (Some(_), 0) if self.plain_fx(l.to) => { next = Some(l.to); break }
                    _ => {}
                }
            }
            let Some(n) = next else { return Some(c) };
            c.end = None;
            c.fx.push(n);
            cur = n;
        }
        Some(c)
    }
    pub fn blend_of(&self, obj: u32) -> Option<usize> {
        let c = self.chain(obj)?;
        self.node(c.blend.unwrap_or(c.layer)).map(|n| n.blend)
    }
    /// On the layer's node, and on the Blend that lays it over another when there is one: both
    /// always say the same.
    pub fn set_blend(&mut self, obj: u32, mode: usize) {
        let Some(c) = self.chain(obj) else { return };
        for id in std::iter::once(c.layer).chain(c.blend) { if let Some(n) = self.node_mut(id) { n.blend = mode } }
    }
    fn owners(&self) -> Vec<u32> { self.nodes.iter().filter(|n| matches!(n.kind, Layer | Group)).map(|n| n.obj).collect() }
    /// The mode written on a node: Layer, Group or Blend.
    pub fn mode_of(&self, id: u32) -> usize {
        match self.node(id) { Some(n) if matches!(n.kind, Layer | Group) => self.blend_of(n.obj).unwrap_or(0), Some(n) => n.blend, None => 0 }
    }
    pub fn set_mode(&mut self, id: u32, mode: usize) {
        let own = match self.node(id) { Some(n) if matches!(n.kind, Layer | Group) => Some(n.obj), Some(n) if n.kind == Blend => self.owners().into_iter().find(|o| self.chain(*o).is_some_and(|c| c.blend == Some(id))), _ => return };
        match own { Some(o) => self.set_blend(o, mode), None => if let Some(n) = self.node_mut(id) { n.blend = mode } }
    }
    /// A link made by hand. A layer laid over another by a Blend gives it its mode, and what goes
    /// through a Blend into a merge is no longer also there by itself: it would show twice.
    pub fn wire(&mut self, from: u32, out: usize, to: u32, input: usize) -> bool {
        let was: Vec<(u32, Option<u32>)> = self.owners().into_iter().map(|o| (o, self.chain(o).and_then(|c| c.blend))).collect();
        if !self.connect(from, out, to, input) { return false }
        let twice: Vec<Link> = self.links.iter().copied().filter(|l| l.out == 0 && self.kind(l.to) == Some(Merge) && !(l.from == from && l.to == to) && self.joined_into(l.from, l.to)).collect();
        if !twice.is_empty() { self.unlink(|l| twice.contains(l)) }
        for (o, b) in was {
            let Some(c) = self.chain(o) else { continue };
            let Some(n) = c.blend.filter(|x| Some(*x) != b) else { continue };
            let (own, new) = (self.node(c.layer).map_or(0, |n| n.blend), self.node(n).map_or(0, |n| n.blend));
            self.set_blend(o, if new == 0 { own } else { new });
        }
        true
    }
    /// The image of `from` gets to the merge `to` through a Blend or a Mask Mix.
    fn joined_into(&self, from: u32, to: u32) -> bool {
        let mut todo: Vec<(u32, bool)> = vec![(from, false)];
        let mut seen = HashSet::new();
        while let Some((id, joined)) = todo.pop() {
            for l in self.links.iter().filter(|l| l.from == id && l.out == 0) {
                if l.to == to { if joined { return true } continue }
                let j = match self.kind(l.to) { Some(Blend | MaskMix) if l.input < 2 => true, _ if l.input == 0 && self.plain_fx(l.to) => joined, _ => continue };
                if seen.insert((l.to, j)) { todo.push((l.to, j)) }
            }
        }
        false
    }
    /// Lay two nodes one over the other with the Blend (or Mask Mix) `id`, in their place in the
    /// picture: the lower one, or else the first, on the Background.
    pub fn join(&mut self, id: u32, a: u32, b: u32) -> bool {
        let tail = |g: &Graph, n: u32| match g.node(n) { Some(x) if matches!(x.kind, Layer | Group) => g.chain(x.obj).map_or(n, |c| *c.fx.last().unwrap_or(&c.layer)), _ => n };
        let (mut lo, mut hi) = (tail(self, a), tail(self, b));
        // Where each goes now: it goes there through the new node instead.
        let at = |g: &Graph, n: u32| g.links.iter().copied().find(|l| l.from == n && l.out == 0 && match g.kind(l.to) { Some(Merge) => true, Some(Blend | MaskMix) => l.input < 2, _ => false });
        if let (Some(x), Some(y)) = (at(self, lo), at(self, hi)) { if x.to == y.to && x.input > y.input { (lo, hi) = (hi, lo) } }
        if lo == hi || [lo, hi].iter().any(|n| self.out_type(*n, 0) != Some(Sock::Image)) { return false }
        let before = self.links.clone();
        let (x, y) = (at(self, lo), at(self, hi));
        let mode = self.slot_mode(hi);
        self.unlink(|l| Some(*l) == x || Some(*l) == y);
        let mut done = self.connect(lo, 0, id, 0) && self.connect(hi, 0, id, 1);
        if let Some(p) = x.or(y).filter(|_| done) {
            let i = if self.kind(p.to) == Some(Merge) { p.input.min(self.slots(p.to)) } else { p.input };
            done = self.connect(id, 0, p.to, i);
        }
        if !done { self.links = before; return false }
        self.set_mode(id, mode);
        let p = [lo, hi].map(|n| self.node(n).map_or([0.0; 2], |n| n.pos));
        if let Some(n) = self.node_mut(id) { n.pos = [p[0][0].max(p[1][0]) + STEP, (p[0][1] + p[1][1]) / 2.0] }
        self.placed(&[id]);
        true
    }
    pub fn add_fx(&mut self, obj: u32, kind: Kind) -> Option<u32> {
        let c = self.chain(obj)?;
        let tail = *c.fx.last().unwrap_or(&c.layer);
        let p = self.node(tail)?.pos;
        let n = self.add(kind, [p[0] + STEP, p[1]]);
        match c.end {
            Some(l) => { self.splice(n, l); }
            None => { self.connect(tail, 0, n, if kind == Blend { 1 } else { 0 }); }
        }
        self.placed(&[n]);
        Some(n)
    }
    /// Exchange two layers in the stack: each takes the place of the other, with its mode.
    pub fn swap_layers(&mut self, a: u32, b: u32) {
        let (Some(ca), Some(cb)) = (self.chain(a), self.chain(b)) else { return };
        let (Some(la), Some(lb)) = (ca.end, cb.end) else { return };
        let modes = (self.blend_of(a), self.blend_of(b));
        let before = self.links.clone();
        for l in &mut self.links {
            if *l == la { (l.from, l.out) = (lb.from, lb.out) } else if *l == lb { (l.from, l.out) = (la.from, la.out) }
        }
        // A mask taken further down the stack could now go round in circles.
        if self.reaches(la.to, lb.from) || self.reaches(lb.to, la.from) { self.links = before; return }
        for (o, m) in [(a, modes.0), (b, modes.1)] { if let Some(m) = m { self.set_blend(o, m) } }
        // Their nodes trade rows, so the links do not cross.
        if !self.manual { self.tidy_nodes() } else if la.to == lb.to {
            let y = |g: &Graph, id| g.node(id).map_or(0.0, |n| n.pos[1]);
            let d = y(self, cb.layer) - y(self, ca.layer);
            self.shift(&ca, d);
            self.shift(&cb, -d);
        }
    }
    fn shift(&mut self, c: &Chain, d: f32) {
        let ids: Vec<u32> = std::iter::once(c.layer).chain(c.fx.iter().copied()).collect();
        self.carry(&ids, vec2(0.0, d));
    }
    /// Bottom-to-top layers when the graph is a plain stack in Normal mode. The viewer can then
    /// draw layers directly on the GPU.
    /// `whole` tells which groups are fully opaque; their layers simply join the stack.
    pub fn plain_stack(&self, whole: &dyn Fn(u32) -> bool) -> Option<Vec<u32>> { self.stack_as(whole, false) }
    /// The same, with `flat` as if every blend mode were Normal.
    pub fn stack_as(&self, whole: &dyn Fn(u32) -> bool, flat: bool) -> Option<Vec<u32>> {
        let mut v = vec![];
        self.plain(self.source(self.output()?, 0), whole, flat, 0, &mut v)?;
        Some(v)
    }
    fn plain(&self, l: Option<Link>, whole: &dyn Fn(u32) -> bool, flat: bool, depth: u32, v: &mut Vec<u32>) -> Option<()> {
        let Some(l) = l else { return Some(()) };
        let n = self.node(l.from)?;
        if n.muted || l.out != 0 || depth > 200 { return None }
        match n.kind {
            Layer => v.push(n.obj),
            Group if whole(n.obj) => self.plain(self.source(n.id, 0), whole, flat, depth + 1, v)?,
            Merge => for s in self.slot_links(n.id) {
                if !flat && self.slot_mode(s.from) != 0 { return None }
                self.plain(Some(s), whole, flat, depth + 1, v)?
            },
            Blend => {
                let full = n.params.first().is_some_and(|p| !p.animated() && p.default >= 100.0);
                if !flat && n.blend != 0 || !full || self.source(n.id, 2).is_some() || self.source(n.id, 3).is_some() { return None }
                for i in 0..2 { self.plain(self.source(n.id, i), whole, flat, depth + 1, v)? }
            }
            _ => return None,
        }
        Some(())
    }

    // ------------------------------------------------------------ groups

    /// The layers and groups that end up in a slot, and the nodes that join them.
    fn unit_of(&self, s: Link) -> Unit {
        fn go(g: &Graph, l: Link, path: &mut Vec<Link>, u: &mut Unit) {
            if path.contains(&l) { return }
            path.push(l);
            match g.node(l.from) {
                Some(n) if matches!(n.kind, Layer | Group) => if let Some(c) = g.chain(n.obj) {
                    if c.end.is_some_and(|e| path.contains(&e)) && !u.items.contains(&n.obj) {
                        u.items.push(n.obj);
                        u.nodes.retain(|x| !c.fx.contains(x));
                    }
                },
                Some(n) => {
                    u.nodes.push(n.id);
                    let next: Vec<Link> = match n.kind { Merge => g.slot_links(n.id), Blend | MaskMix => (0..2).filter_map(|i| g.source(n.id, i)).collect(), _ if g.plain_fx(n.id) => g.source(n.id, 0).into_iter().collect(), _ => vec![] };
                    for x in next { go(g, x, path, u) }
                }
                None => {}
            }
        }
        let mut u = Unit { src: (s.from, s.out), items: vec![], nodes: vec![] };
        go(self, s, &mut vec![], &mut u);
        u
    }
    /// Wire stacks of layers and groups, bottom first: the first one is the scene, the others feed
    /// the group node of their object. What was joined by hand stays so as long as it holds
    /// neighbours; effects placed between two layers belong to the one below.
    pub fn restack(&mut self, stacks: &[(Option<u32>, Vec<u32>)]) {
        let Some(out) = self.output() else { return };
        let listed: Vec<u32> = stacks.iter().flat_map(|s| s.1.iter().copied()).collect();
        let chains: HashMap<u32, Chain> = listed.iter().filter_map(|o| Some((*o, self.chain(*o)?))).collect();
        let fresh: Vec<u32> = self.nodes.iter().filter(|n| n.kind == Group && !self.links.iter().any(|l| l.from == n.id || l.to == n.id)).map(|n| n.id).collect();
        // ---- what is there
        let mut units: Vec<Unit> = vec![];
        let mut beside: HashMap<Spot, Vec<Part>> = HashMap::new();
        let (mut merges, mut ends, mut tops) = (HashMap::<Option<u32>, Vec<u32>>::new(), HashMap::new(), HashMap::new());
        let mut cut: Vec<Link> = vec![];
        let heads: Vec<(Option<u32>, u32)> = std::iter::once((None, out)).chain(self.nodes.iter().filter(|n| n.kind == Group).map(|n| (Some(n.obj), n.id))).collect();
        for (g, head) in heads {
            // Effects over the whole picture stay last.
            let mut end = head;
            while let Some(l) = self.source(end, 0).filter(|l| self.plain_fx(l.from)) { end = l.from }
            if self.source(end, 0).is_some_and(|l| matches!(self.kind(l.from), Some(Layer | Group))) { end = head }
            ends.insert(g, end);
            // From the top down: merges, each with what is laid over the one below.
            let mut levels: Vec<(Vec<Link>, Option<Part>)> = vec![];
            let (mut cur, mut over) = (self.source(end, 0), None);
            while let Some(l) = cur.take() {
                cut.push(l);
                if self.kind(l.from) != Some(Merge) { levels.push((vec![l], over)); break }
                merges.entry(g).or_default().push(l.from);
                let mut slots = self.slot_links(l.from);
                cut.extend(&slots);
                let mut up = None;
                if let Some(s) = slots.first().copied() {
                    let (mut n, mut low) = (s, None);
                    while self.plain_fx(n.from) { low = Some(n.from); match self.source(n.from, 0) { Some(x) => n = x, None => break } }
                    if self.kind(n.from) == Some(Merge) && self.links.iter().filter(|x| x.from == n.from).count() == 1 {
                        slots.remove(0);
                        up = low.map(|f| Part::Over(f, s.from));
                        cur = Some(n);
                    }
                }
                levels.push((slots, over));
                over = up;
            }
            let mut spot = Spot::Bottom(g);
            for (slots, over) in levels.into_iter().rev() {
                for s in slots {
                    let u = self.unit_of(s);
                    match u.items.last() { Some(o) => { spot = Spot::After(*o); units.push(u) } None => beside.entry(spot).or_default().push(Part::Slot(s.from, s.out)) }
                }
                if let Some(o) = over { beside.entry(spot).or_default().push(o) }
            }
            tops.insert(g, spot);
        }
        // What was after a group that is gone goes after the last thing it held.
        let gone: Vec<u32> = units.iter().flat_map(|u| u.items.iter().copied()).filter(|o| !listed.contains(o)).collect();
        for o in gone {
            let Some(v) = beside.remove(&Spot::After(o)) else { continue };
            let mut to = Spot::After(o);
            for _ in 0..64 { match to { Spot::After(x) if !listed.contains(&x) => match tops.get(&Some(x)) { Some(t) => to = *t, None => break }, _ => break } }
            beside.entry(to).or_default().extend(v);
        }
        // ---- what it becomes
        let before: Vec<u32> = units.iter().flat_map(|u| u.items.iter().copied()).filter(|o| listed.contains(o)).collect();
        let mut plans: Vec<(Option<u32>, Vec<Part>)> = vec![];
        let mut whole: HashSet<usize> = HashSet::new();
        for (g, list) in stacks {
            let mut parts = beside.remove(&Spot::Bottom(*g)).unwrap_or_default();
            let mut i = 0;
            while i < list.len() {
                let o = list[i];
                let Some(c) = chains.get(&o) else { i += 1; continue };
                let mut n = 1;
                match units.iter().position(|u| u.items.contains(&o)) {
                    Some(k) if list[i..].starts_with(&units[k].items) => { whole.insert(k); n = units[k].items.len(); parts.push(Part::Slot(units[k].src.0, units[k].src.1)) }
                    // A layer taken out of the picture by hand stays out of it.
                    None if c.end.is_none_or(|e| self.kind(e.to) != Some(Merge)) && self.kind(c.layer) == Some(Layer) => {}
                    _ => { cut.extend(c.end); parts.push(Part::Slot(*c.fx.last().unwrap_or(&c.layer), 0)) }
                }
                for o in &list[i..i + n] { parts.extend(beside.remove(&Spot::After(*o)).unwrap_or_default()) }
                i += n;
            }
            plans.push((*g, parts));
        }
        // ---- wiring
        let broken: Vec<u32> = units.iter().enumerate().filter(|(k, _)| !whole.contains(k)).flat_map(|(_, u)| u.nodes.iter().copied()).filter(|n| matches!(self.kind(*n), Some(Blend | MaskMix | Merge))).collect();
        let mut spare: Vec<u32> = merges.values().flatten().copied().chain(cut.iter().map(|l| l.to).filter(|m| self.kind(*m) == Some(Merge))).collect();
        self.links.retain(|l| !cut.contains(l) && !broken.contains(&l.from) && !broken.contains(&l.to));
        self.nodes.retain(|n| !broken.contains(&n.id));
        for (g, parts) in plans {
            let Some(end) = ends.get(&g).copied() else { continue };
            let mut own = merges.remove(&g).unwrap_or_default();
            own.retain(|m| self.node(*m).is_some());
            // The topmost merge stays the topmost one.
            let main = if own.is_empty() { None } else { Some(own.remove(0)) };
            let mut cur: Vec<(u32, usize)> = vec![];
            let mut fill = |s: &mut Graph, m: Option<u32>, cur: &[(u32, usize)]| -> u32 {
                let pos = cur.iter().filter_map(|c| s.node(c.0)).fold([f32::MIN, f32::MAX], |a, n| [a[0].max(n.pos[0] + STEP), a[1].min(n.pos[1])]);
                let m = m.unwrap_or_else(|| s.add(Merge, if cur.is_empty() { [0.0; 2] } else { pos }));
                spare.retain(|x| *x != m);
                for (n, o) in cur { let top = s.slots(m); s.connect(*n, *o, m, top); }
                m
            };
            for p in parts {
                match p {
                    Part::Slot(n, o) => cur.push((n, o)),
                    Part::Over(first, last) => {
                        if !cur.is_empty() { let m = fill(self, own.pop(), &cur); self.connect(m, 0, first, 0); }
                        cur = vec![(last, 0)];
                    }
                }
            }
            let m = fill(self, main, &cur);
            self.connect(m, 0, end, 0);
        }
        // Merges with nothing left to put together.
        spare.retain(|m| self.slots(*m) == 0);
        self.links.retain(|l| !spare.contains(&l.from));
        self.nodes.retain(|n| !spare.contains(&n.id));
        self.compact();
        // ---- places
        if !self.manual { return self.tidy_nodes() }
        for id in fresh {
            // In the place of the topmost layer it takes in.
            let Some(l) = self.source(id, 0) else { continue };
            let Some(p) = self.slot_links(l.from).iter().filter_map(|l| self.node(l.from)).map(|n| n.pos).min_by(|a, b| a[1].total_cmp(&b[1])) else { continue };
            if let Some(n) = self.node_mut(id) { n.pos = p }
        }
        let after: Vec<u32> = listed.iter().copied().filter(|o| before.contains(o)).collect();
        if after != before.iter().copied().filter(|o| after.contains(o)).collect::<Vec<_>>() || after.len() != listed.len() { self.sort_rows() }
        self.untangle();
        self.spread(&self.nodes.iter().map(|n| n.id).collect::<Vec<_>>());
    }
    /// The layers and groups in the picture of the scene, or of a group, bottom first.
    pub fn drawn(&self, g: Option<u32>) -> Vec<u32> {
        let head = match g { None => self.output(), Some(o) => self.nodes.iter().find(|n| n.kind == Group && n.obj == o).map(|n| n.id) };
        head.and_then(|h| self.source(h, 0)).map_or(vec![], |l| self.unit_of(l).items)
    }
    /// Another place for a slot of a merge, counted from the bottom among the others.
    pub fn move_slot(&mut self, m: u32, slot: usize, to: usize) {
        let mut v = self.slot_links(m);
        if slot >= v.len() { return }
        let l = v.remove(slot);
        v.insert(to.min(v.len()), l);
        self.links.retain(|l| l.to != m);
        self.links.extend(v.into_iter().enumerate().map(|(input, l)| Link { input, ..l }));
    }
    /// Nodes in the order of the merges.
    pub fn in_rows(&mut self) { if self.manual { self.sort_rows() } else { self.tidy_nodes() } }
    /// The nodes of the layers of each merge trade rows until they are in its order.
    fn sort_rows(&mut self) {
        let merges: Vec<u32> = self.nodes.iter().filter(|n| n.kind == Merge).map(|n| n.id).collect();
        for m in merges {
            let rows: Vec<Chain> = self.slot_links(m).into_iter().filter_map(|l| {
                let n = self.node(self.carrier(l.from)?)?;
                self.chain(n.obj).filter(|c| c.end == Some(l))
            }).collect();
            let y = |g: &Graph, c: &Chain| g.node(c.layer).map_or(0.0, |n| n.pos[1]);
            let mut ys: Vec<f32> = rows.iter().map(|c| y(self, c)).collect();
            // The topmost layer on top.
            ys.sort_by(|a, b| b.total_cmp(a));
            for (c, to) in rows.iter().zip(ys) { let d = to - y(self, c); if d != 0.0 { self.shift(c, d) } }
        }
    }
    /// Push nodes to the right of what feeds them, without touching those already in order.
    fn untangle(&mut self) { for id in self.nodes.iter().map(|n| n.id).collect::<Vec<_>>() { self.make_room(id); } }

    // ------------------------------------------------------------ older files

    /// A graph from before 0.2.38 had a Blend node for each layer. Their modes go on the layers,
    /// which go into merges; a Blend that also masked or faded its layer stays for that. The
    /// picture is the same.
    pub fn modernize(&mut self) {
        if std::mem::replace(&mut self.merged, true) { return }
        let follow = |g: &Graph, id: u32| -> Option<u32> {
            let mut cur = id;
            for _ in 0..=g.nodes.len() {
                let (n, end) = g.links.iter().filter(|l| l.from == cur && l.out == 0).find_map(|l| match (g.kind(l.to)?, l.input) {
                    (Blend, 1) => Some((l.to, true)),
                    (Blend | Output | MaskMix | Group, _) => None,
                    (_, 0) => Some((l.to, false)),
                    _ => None,
                })?;
                if end { return Some(n) }
                cur = n;
            }
            None
        };
        let mut owner: HashMap<u32, u32> = HashMap::new();
        for n in self.nodes.iter().filter(|n| matches!(n.kind, Layer | Group)) { if let Some(b) = follow(self, n.id) { owner.entry(b).or_insert(n.id); } }
        // The Blend a Blend lies under, when it is all it feeds.
        let above = |g: &Graph, b: u32| { let mut l = g.links.iter().filter(|l| l.from == b); match (l.next(), l.next()) { (Some(l), None) if l.input == 0 && owner.contains_key(&l.to) => Some(l.to), _ => None } };
        let tops: Vec<u32> = self.nodes.iter().map(|n| n.id).filter(|b| owner.contains_key(b) && above(self, *b).is_none()).collect();
        for top in tops {
            let mut run = vec![top];
            while let Some(l) = self.source(*run.last().unwrap(), 0).filter(|l| owner.contains_key(&l.from) && above(self, l.from) == run.last().copied()) { run.push(l.from) }
            let (pos, preview) = self.node(top).map_or(([0.0; 2], false), |n| (n.pos, n.preview));
            let m = self.add(Merge, pos);
            if let Some(n) = self.node_mut(m) { n.preview = preview }
            let mut slots: Vec<(u32, usize)> = self.source(*run.last().unwrap(), 0).map(|l| (l.from, l.out)).into_iter().collect();
            for l in self.links.iter_mut().filter(|l| l.from == top) { l.from = m }
            for b in run.into_iter().rev() {
                let Some(n) = self.node(b).cloned() else { continue };
                if let Some(l) = self.node_mut(owner[&b]) { l.blend = n.blend }
                let simple = !n.muted && n.params.first().is_none_or(|p| !p.animated() && p.default >= 100.0) && self.source(b, 2).is_none() && self.source(b, 3).is_none();
                if simple {
                    slots.extend(self.source(b, 1).map(|l| (l.from, l.out)));
                    self.links.retain(|l| l.from != b && l.to != b);
                    self.nodes.retain(|n| n.id != b);
                } else {
                    self.links.retain(|l| l.from != b && !(l.to == b && l.input == 0));
                    if let Some(n) = self.node_mut(b) { n.blend = 0 }
                    slots.push((b, 0));
                }
            }
            for (input, (from, out)) in slots.into_iter().enumerate() { self.links.push(Link { from, out, to: m, input }) }
        }
    }
    /// In a scene from before 0.2.40, groups made one picture: those whose look would change stay
    /// so. The nodes are put in order, groups folded.
    pub fn settle(&mut self) {
        if std::mem::replace(&mut self.through, true) { return }
        let ids: Vec<u32> = self.nodes.iter().filter(|n| n.kind == Group && self.mixes(n.id)).map(|n| n.id).collect();
        for n in self.nodes.iter_mut().filter(|n| ids.contains(&n.id)) { n.apart = true }
        self.tidy_nodes();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node_fx::{blank, Ctx};
    /// A graph wired as versions up to 0.2.32 did: a Blend per layer.
    fn old(objs: &[u32]) -> Graph {
        let mut g = Graph::new();
        g.merged = false;
        let out = g.output().unwrap();
        for (i, o) in objs.iter().enumerate() {
            let l = g.add(Layer, [0.0, i as f32 * 290.0]);
            g.node_mut(l).unwrap().obj = *o;
            let b = g.add(Blend, [290.0 + i as f32 * 270.0, i as f32 * 145.0]);
            if let Some(p) = g.source(out, 0) { g.connect(p.from, p.out, b, 0); }
            g.connect(b, 0, out, 0);
            g.connect(l, 0, b, 1);
        }
        g
    }
    fn at(g: &Graph, kind: Kind, k: usize) -> u32 { g.nodes.iter().filter(|n| n.kind == kind).nth(k).unwrap().id }
    /// Each layer in its own colour, see-through and over a part of the picture.
    fn shown(g: &Graph) -> Vec<u8> {
        let layer = |o: u32| {
            let mut p = blank(24, 24);
            let a = 120 + (o * 37 % 120);
            let c = [o * 53 % 256, o * 91 % 256, o * 17 % 256].map(|c| (c * a / 255) as u8);
            for y in 0..24u32 { for x in 0..24u32 { if (x + o * 5) % 24 < 15 && (y + o * 3) % 24 < 17 { let i = ((y * 24 + x) * 4) as usize; p.data_mut()[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], a as u8]) } } }
            p
        };
        let mut c = Ctx { graph: g, layer: &layer, group: &|_| 0.8, w: 24, h: 24, scale: 1.0, frame: 0.0, linear: false, origin: [0.0; 2], memo: HashMap::new(), layer_key: &|o| o as u64, store: None, keys: HashMap::new(), skins: None };
        c.output().data().to_vec()
    }
    fn near(a: &[u8], b: &[u8]) -> bool { a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 3) }
    fn count(g: &Graph, k: Kind) -> usize { g.nodes.iter().filter(|n| n.kind == k).count() }

    #[test]
    fn older_graphs_become_merges_with_the_same_picture() {
        let mut g = old(&[1, 2, 3, 4, 5, 6]);
        for (k, m) in [(1, 1), (3, 4), (4, 7)] { let b = at(&g, Blend, k); g.node_mut(b).unwrap().blend = m }
        let was = shown(&g);
        g.modernize();
        assert_eq!((count(&g, Blend), count(&g, Merge), g.nodes.len()), (0, 1, 8));
        assert!(near(&was, &shown(&g)));
        assert_eq!((1..=6).map(|o| g.blend_of(o).unwrap()).collect::<Vec<_>>(), [0, 1, 0, 4, 7, 0]);
        let same = g.clone();
        g.modernize();
        assert!(g == same, "once only");
        // Faded, masked, muted, with effects between the layers and over them all.
        let mut g = old(&[1, 2, 3, 4, 5, 6]);
        let b: Vec<u32> = (0..6).map(|k| at(&g, Blend, k)).collect();
        for (k, m) in [(1, 1), (2, 2), (3, 4)] { g.node_mut(b[k]).unwrap().blend = m }
        g.node_mut(b[1]).unwrap().params[0].default = 40.0;
        let mask = at(&g, Layer, 0);
        assert!(g.connect(mask, 1, b[2], 2));
        g.node_mut(b[4]).unwrap().muted = true;
        let l = g.links.iter().copied().find(|l| l.from == b[3]).unwrap();
        let fx = g.add(Invert, [0.0; 2]);
        assert!(g.splice(fx, l));
        let out = g.output().unwrap();
        let l = g.source(out, 0).unwrap();
        let last = g.add(Hsv, [0.0; 2]);
        g.node_mut(last).unwrap().params[0].default = 90.0;
        assert!(g.splice(last, l));
        let was = shown(&g);
        g.modernize();
        assert_eq!((count(&g, Blend), count(&g, Merge)), (3, 2), "only the Blends that did more");
        assert!(near(&was, &shown(&g)));
        assert_eq!(g.source(out, 0).unwrap().from, last);
        assert_eq!(g.blend_of(3), Some(2));
    }
    #[test]
    fn nodes_do_not_lie_on_one_another() {
        let over = |g: &Graph| crate::node_layout::clear(g).is_err();
        let mut g = Graph::new();
        for o in 1..=5 { g.add_layer(o) }
        g.add_group(100);
        g.restack(&[(None, vec![4, 5]), (Some(100), vec![1, 2, 3])]);
        assert!(!over(&g));
        for o in [4, 3, 5, 100] { g.add_fx(o, Shadow); assert!(!over(&g), "effect on {o}") }
        let mut g = old(&[1, 2, 3, 4]);
        g.modernize();
        assert!(!over(&g));
    }
    #[test]
    fn a_merge_takes_one_more_each_time_and_closes_its_gaps() {
        let mut g = Graph::new();
        for o in 1..=20 { g.add_layer(o) }
        assert_eq!(g.nodes.len(), 22, "a node per layer, one merge and the output");
        let m = at(&g, Merge, 0);
        let order = |g: &Graph| g.plain_stack(&|_| true).unwrap();
        assert_eq!(order(&g), (1..=20).collect::<Vec<_>>());
        assert!(g.in_type(m, 20).is_some() && g.in_type(m, 21).is_none());
        // Taken out, then put back lower: the others make room.
        let l = g.slot_links(m)[4];
        g.unlink(|x| *x == l);
        assert!(g.slot_links(m).iter().enumerate().all(|(i, l)| l.input == i));
        assert!(g.wire(l.from, 0, m, 0));
        assert_eq!(&order(&g)[..3], [5, 1, 2]);
        // An effect dropped on a slot stays in it, with the mode of its layer.
        g.set_blend(2, 3);
        let l = g.slot_links(m)[2];
        let fx = g.add(Invert, [0.0; 2]);
        assert!(g.splice(fx, l) && g.slot_links(m)[2].from == fx && g.slot_mode(fx) == 3);
        g.remove(fx);
        assert_eq!(g.slot_links(m)[2], l);
        // Layers trade places with their modes and their rows.
        let y = |g: &Graph, o| g.node(g.chain(o).unwrap().layer).unwrap().pos[1];
        let (a, b) = (y(&g, 2), y(&g, 3));
        g.swap_layers(2, 3);
        assert!(b < a && y(&g, 2) < y(&g, 3), "the layer above is above");
        assert_eq!((g.blend_of(2), g.blend_of(3)), (Some(3), Some(0)));
        assert_eq!(g.stack_as(&|_| true, true).unwrap()[2..4], [3, 2]);
    }
    #[test]
    fn a_blend_wired_by_hand_takes_layers_out_of_the_merge() {
        let mut g = Graph::new();
        for o in 1..=3 { g.add_layer(o) }
        g.set_blend(3, 1);
        let was = shown(&g);
        let (m, l) = (at(&g, Merge, 0), [1, 2, 3].map(|o| g.chain(o).unwrap().layer));
        let b = g.add(Blend, [0.0; 2]);
        assert!(g.wire(l[1], 0, b, 0) && g.wire(l[2], 0, b, 1) && g.wire(b, 0, m, 3));
        assert_eq!(g.slot_links(m).iter().map(|l| l.from).collect::<Vec<_>>(), [l[0], b], "each shows once");
        assert_eq!((g.chain(3).unwrap().blend, g.mode_of(b), g.blend_of(3)), (Some(b), 1, Some(1)), "with the mode it had");
        g.set_blend(3, 2);
        assert_eq!(g.mode_of(b), 2);
        g.set_mode(b, 1);
        g.remove(b);
        assert_eq!((g.blend_of(3), g.slots(m)), (Some(1), 3));
        assert_eq!(was, shown(&g));
    }
    /// Whatever is done to groups, every layer shows once, in order, and what was joined by hand
    /// never breaks the graph.
    #[test]
    fn groups_and_nodes_wired_by_hand_live_together() {
        let mut seed = 11u32;
        let mut rnd = |n: usize| { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; seed as usize % n.max(1) };
        for run in 0..60 {
            let mut p = crate::model::Project::new();
            for _ in 0..5 { p.add_column(crate::model::LevelKind::Vector); }
            for step in 0..25 {
                let all: Vec<u32> = p.columns.iter().map(|c| c.obj).chain(p.groups.iter().map(|g| g.obj)).collect();
                let (a, b) = (all[rnd(all.len())], all[rnd(all.len())]);
                let op = rnd(9);
                let dump = |g: &Graph| g.nodes.iter().map(|n| format!("{}{:?}{}<-{:?}\n", n.id, n.kind, n.obj, g.links.iter().filter(|l| l.to == n.id).map(|l| (l.input, l.from)).collect::<Vec<_>>())).collect::<String>();
                let was = dump(&p.graph);
                match op {
                    0 if p.groups.len() < 4 => { p.add_group(&[a], None); }
                    1 if !p.groups.is_empty() => { let g = p.groups[rnd(p.groups.len())].obj; p.ungroup(g) }
                    2 => p.nudge(a, rnd(2) == 0),
                    3 => { p.graph.add_fx(a, [Invert, Gaussian, SetAlpha, Blend][rnd(4)]); }
                    4 => {
                        let n = |p: &crate::model::Project, o| p.graph.chain(o).unwrap().layer;
                        let id = p.graph.add(Blend, [0.0; 2]);
                        let (a, b) = (n(&p, a), n(&p, b));
                        if !p.graph.join(id, a, b) { p.graph.remove(id) }
                    }
                    5 => { let m: Vec<u32> = p.graph.nodes.iter().filter(|n| matches!(n.kind, Merge | Invert | Blend)).map(|n| n.id).collect(); let m = m[rnd(m.len())]; if p.graph.removable(m) { p.graph.remove(m) } }
                    6 => {
                        // An effect over the lower layers of a merge.
                        let ms: Vec<u32> = p.graph.nodes.iter().filter(|n| n.kind == Merge && p.graph.slots(n.id) > 2).map(|n| n.id).collect();
                        if !ms.is_empty() {
                            let m = ms[rnd(ms.len())];
                            let (low, fx) = (p.graph.add(Merge, [0.0; 2]), p.graph.add(Invert, [0.0; 2]));
                            for l in p.graph.slot_links(m).into_iter().take(2) { p.graph.unlink(|x| x.from == l.from && x.to == m); let k = p.graph.slots(low); assert!(p.graph.connect(l.from, l.out, low, k)) }
                            assert!(p.graph.connect(low, 0, fx, 0) && p.graph.connect(fx, 0, m, 0));
                        }
                    }
                    _ => { let g = if p.groups.is_empty() || rnd(3) == 0 { None } else { Some(p.groups[rnd(p.groups.len())].obj) }; let to = rnd(p.columns.len() + 1); p.arrange(&[a], to, g) }
                }
                let g = &p.graph;
                let n = |id: u32| g.node(id).is_some();
                assert!(g.links.iter().all(|l| n(l.from) && n(l.to)), "run {run} step {step}: a link to nothing");
                for m in g.nodes.iter().filter(|n| n.kind == Merge) { assert!(g.slot_links(m.id).iter().enumerate().all(|(i, l)| l.input == i)) }
                assert_eq!(g.nodes.iter().filter(|n| matches!(n.kind, Layer | Group)).count(), p.columns.len() + p.groups.len());
                // Every layer gets to the output, once.
                fn seen(g: &Graph, id: u32, out: &mut Vec<u32>, depth: usize) {
                    assert!(depth < 200, "round in circles");
                    if let Some(n) = g.node(id).filter(|n| n.kind == Layer) { out.push(n.obj) }
                    let k = g.kind(id).unwrap();
                    let v = match k { Merge => g.slot_links(id), Blend => (0..2).filter_map(|i| g.source(id, i)).collect(), Layer => vec![], _ => g.source(id, 0).into_iter().collect() };
                    for l in v { seen(g, l.from, out, depth + 1) }
                }
                let mut v = vec![];
                seen(g, g.output().unwrap(), &mut v, 0);
                let want: Vec<u32> = p.columns.iter().map(|c| c.obj).collect();
                let mut sorted = v.clone();
                sorted.sort();
                let mut all = want.clone();
                all.sort();
                assert_eq!(sorted, all, "run {run} step {step}: each layer once, op {op} on {a} {b}\n{was}\n{}", dump(&p.graph));
                if !p.groups.is_empty() && step > 0 { p.tidy(); let mut v = vec![]; seen(&p.graph, p.graph.output().unwrap(), &mut v, 0); assert_eq!(v, want, "run {run} step {step}: in order") }
            }
        }
    }
}

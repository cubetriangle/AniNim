//! Groups that only tidy up: their layers blend with all that is below, as if not grouped.
//!
//! The picture is worked out on a copy of the graph in which the layers of such groups stand in
//! the merge the group goes into, each with its own mode. What comes after the group's node goes
//! on each of them; an outline, a shadow or a glow takes the shape of the whole group instead.
//! Layers in Normal that follow one another make one picture first: the result is the same.
use crate::node_fx::{Graph, Kind, Link, Role};
use Kind::*;

/// Position of Add among the blend modes.
pub const ADD: usize = 4;

enum Part {
    One { from: u32, out: usize, mode: usize, /** Counts in the shape of the group. */ shape: bool },
    /// Laid over what is below as far as the opacity of a group.
    Fade(Vec<Part>, u32),
}
use Part::*;
fn plain(v: &[Part]) -> bool { v.iter().all(|p| matches!(p, One { mode: 0, .. })) }

impl Graph {
    /// The layers of the group of node `id` have blend modes that act on what is below the group.
    pub fn sees_through(&self, id: u32) -> bool { self.node(id).is_some_and(|n| n.kind == Group && !n.apart && !n.muted) && self.mixes(id) }
    /// Something in the group, itself a slot of its merges, is not in Normal.
    pub fn mixes(&self, id: u32) -> bool {
        fn go(g: &Graph, id: u32, depth: usize) -> bool {
            let Some(l) = g.source(id, 0).filter(|_| depth < 200) else { return false };
            let Some(n) = g.node(l.from) else { return false };
            match n.kind {
                Merge if !n.muted => g.slot_links(n.id).iter().any(|s| g.slot_mode(s.from) != 0 || g.carrier(s.from).is_some_and(|c| g.sees_through(c)) || g.kind_of(s.from) == Some(Merge) && go_merge(g, s.from, depth + 1)),
                Group => g.sees_through(n.id),
                _ if g.plain_fx(n.id) => go(g, n.id, depth + 1),
                _ => false,
            }
        }
        fn go_merge(g: &Graph, m: u32, depth: usize) -> bool { depth < 200 && g.slot_links(m).iter().any(|s| g.slot_mode(s.from) != 0 || g.kind_of(s.from) == Some(Merge) && go_merge(g, s.from, depth + 1)) }
        go(self, id, 0)
    }
    pub(crate) fn kind_of(&self, id: u32) -> Option<Kind> { self.node(id).map(|n| n.kind) }

    /// The graph the picture is worked out on, `None` when it is this one. `opacity` is that of a
    /// group, 0 when it is hidden.
    pub fn spread_out(&self, opacity: &dyn Fn(u32) -> f32) -> Option<Graph> {
        if !self.nodes.iter().any(|n| self.sees_through(n.id)) { return None }
        let mut g = self.clone();
        let mut done = false;
        for m in self.nodes.iter().filter(|n| n.kind == Merge && !n.muted).map(|n| n.id) {
            let slots = self.slot_links(m);
            // Nothing is under the first slot: the group makes the same picture on its own.
            let parts: Vec<Option<Vec<Part>>> = slots.iter().enumerate().map(|(i, l)| if i == 0 { None } else { g.open(self, l, opacity, false, 0) }).collect();
            if parts.iter().all(|p| p.is_none()) { continue }
            done = true;
            let mut cur: Vec<(u32, usize, usize)> = vec![];
            for (l, p) in slots.iter().zip(parts) {
                match p {
                    None => cur.push((l.from, l.out, self.slot_mode(l.from))),
                    Some(p) => g.emit(p, &mut cur),
                }
            }
            g.links.retain(|l| l.to != m);
            g.fill(m, &cur);
        }
        done.then_some(g)
    }
    /// The slots of a merge, bottom first, each with its mode.
    fn fill(&mut self, m: u32, slots: &[(u32, usize, usize)]) {
        for (input, (from, out, mode)) in slots.iter().enumerate() {
            self.links.push(Link { from: *from, out: *out, to: m, input });
            self.modes.insert((m, input), *mode);
        }
    }
    fn emit(&mut self, parts: Vec<Part>, cur: &mut Vec<(u32, usize, usize)>) {
        for p in parts {
            match p {
                One { from, out, mode, .. } => cur.push((from, out, mode)),
                Fade(parts, obj) => {
                    let f = self.add(MaskMix, [0.0; 2]);
                    if let Some(n) = self.node_mut(f) { (n.role, n.obj) = (Role::Fade, obj) }
                    let mut up = vec![];
                    if !cur.is_empty() {
                        let below = self.add(Merge, [0.0; 2]);
                        self.fill(below, cur);
                        self.links.push(Link { from: below, out: 0, to: f, input: 0 });
                        up.push((below, 0, 0));
                    }
                    self.emit(parts, &mut up);
                    let with = self.add(Merge, [0.0; 2]);
                    self.fill(with, &up);
                    self.links.push(Link { from: with, out: 0, to: f, input: 1 });
                    *cur = vec![(f, 0, 0)];
                }
            }
        }
    }
    /// What a link brings, spread out; `None` when it is one picture. `src` is the graph as it
    /// was, `self` the copy the new nodes go in; `inside` a group, merges are spread out too.
    fn open(&mut self, src: &Graph, l: &Link, opacity: &dyn Fn(u32) -> f32, inside: bool, depth: usize) -> Option<Vec<Part>> {
        if l.out != 0 || depth > 100 { return None }
        let (mut fx, mut id) = (vec![], l.from);
        while src.plain_fx(id) { fx.push(id); let s = src.source(id, 0)?; if s.out != 0 || fx.len() > src.nodes.len() { return None } id = s.from }
        let n = src.node(id)?;
        let mut fade = None;
        let mut parts = match n.kind {
            Group if src.sees_through(id) => {
                let o = opacity(n.obj);
                if o <= 0.0 { return None }
                if o < 1.0 { fade = Some(n.obj) }
                let s = src.source(id, 0)?;
                self.open(src, &s, opacity, true, depth + 1)?
            }
            Merge if inside && !n.muted => {
                let mut v = vec![];
                for s in src.slot_links(id) {
                    match self.open(src, &s, opacity, true, depth + 1) {
                        Some(p) => v.extend(p),
                        None => { let mode = src.slot_mode(s.from); v.push(One { from: s.from, out: s.out, mode, shape: mode == 0 }) }
                    }
                }
                v
            }
            _ => return None,
        };
        if plain(&parts) { return None }
        parts = self.runs(parts);
        for f in fx.into_iter().rev().filter(|f| !src.node(*f).is_some_and(|n| n.muted)) { parts = self.after(src, f, parts) }
        if n.kind == Group {
            fn give(v: &mut [Part], to: usize) { for p in v { match p { One { mode, .. } if *mode == 0 => *mode = to, Fade(v, _) => give(v, to), _ => {} } } }
            give(&mut parts, src.slot_mode(l.from));
        }
        Some(match fade { Some(o) => vec![Fade(parts, o)], None => parts })
    }
    /// Pictures in Normal that follow one another, as one.
    fn runs(&mut self, parts: Vec<Part>) -> Vec<Part> {
        let mut out: Vec<Part> = vec![];
        let mut run: Vec<(u32, usize, usize)> = vec![];
        let end = |g: &mut Graph, run: &mut Vec<(u32, usize, usize)>, out: &mut Vec<Part>| {
            match run[..] {
                [] => {}
                [(from, o, _)] => out.push(One { from, out: o, mode: 0, shape: true }),
                _ => { let m = g.add(Merge, [0.0; 2]); g.fill(m, run); out.push(One { from: m, out: 0, mode: 0, shape: true }) }
            }
            run.clear();
        };
        for p in parts {
            match p {
                One { from, out: o, mode: 0, shape: true } => run.push((from, o, 0)),
                p => { end(self, &mut run, &mut out); out.push(p) }
            }
        }
        end(self, &mut run, &mut out);
        out
    }
    /// The effect of node `f` on each part.
    fn after(&mut self, src: &Graph, f: u32, mut parts: Vec<Part>) -> Vec<Part> {
        let Some(kind) = src.kind_of(f) else { return parts };
        let role = match kind { Shadow | Outline => Role::Under, Glow => Role::Over, _ => Role::None };
        if role == Role::None {
            return parts.into_iter().map(|p| match p {
                One { from, out, mode, shape } => One { from: self.again(src, f, from, out, role), out: 0, mode, shape },
                Fade(v, o) => Fade(self.after(src, f, v), o),
            }).collect();
        }
        // A group that fades takes its shadow along.
        if let [Fade(v, o)] = &mut parts[..] { let (v, o) = (std::mem::take(v), *o); return vec![Fade(self.after(src, f, v), o)] }
        fn shape(v: &[Part], all: bool, out: &mut Vec<(u32, usize, usize)>) { for p in v { match p { One { from, out: o, shape: s, .. } => if *s || all { out.push((*from, *o, 0)) }, Fade(v, _) => shape(v, all, out) } } }
        // Layers in Normal draw the shape: a shade in Multiply on the ground casts no shadow. With
        // none of them, all do.
        let mut of = vec![];
        shape(&parts, false, &mut of);
        if of.is_empty() { shape(&parts, true, &mut of) }
        let whole = match of[..] { [(from, out, _)] => (from, out), _ => { let m = self.add(Merge, [0.0; 2]); self.fill(m, &of); (m, 0) } };
        let n = self.again(src, f, whole.0, whole.1, role);
        if role == Role::Under { parts.insert(0, One { from: n, out: 0, mode: 0, shape: false }) } else { parts.push(One { from: n, out: 0, mode: ADD, shape: false }) }
        parts
    }
    /// A copy of the effect `f`, with its mask and linked values, on another picture.
    fn again(&mut self, src: &Graph, f: u32, from: u32, out: usize, role: Role) -> u32 {
        let Some(n) = src.node(f).cloned() else { return from };
        let c = self.add(n.kind, n.pos);
        if let Some(m) = self.node_mut(c) { (m.params, m.role) = (n.params, role) }
        self.links.push(Link { from, out, to: c, input: 0 });
        for l in src.links.iter().filter(|l| l.to == f && l.input > 0) { self.links.push(Link { to: c, ..*l }) }
        c
    }
}

#[cfg(test)]
mod tests {
    use crate::model::{LevelKind, Project};
    use crate::node_fx::Kind;
    use crate::render::{quick, render_frame};
    /// Layers of one colour each, bottom first, the first over the whole picture and the others
    /// over the left `cover` columns.
    fn scene(layers: &[([u8; 4], usize)]) -> (Project, Vec<u32>) {
        let mut p = Project::new();
        (p.width, p.height) = (32, 32);
        p.remove_column(0);
        for (c, cover) in layers {
            let i = p.add_column(LevelKind::Raster);
            p.ensure_drawing(i, 0, false).unwrap().edit_raster().unwrap().px.edit().chunks_exact_mut(4).enumerate().filter(|(k, _)| k % 32 < *cover).for_each(|(_, d)| d.copy_from_slice(c));
        }
        let o = p.columns.iter().map(|c| c.obj).collect();
        (p, o)
    }
    fn px(p: &Project, x: u32) -> [u8; 4] { let c = render_frame(p, 0, 1.0, false).pixel(x, 16).unwrap(); [c.red(), c.green(), c.blue(), c.alpha()] }
    fn near(a: [u8; 4], b: [u8; 4], what: &str) { assert!(a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 3), "{what}: {a:?} {b:?}") }
    const GROUND: ([u8; 4], usize) = ([200, 200, 100, 255], 32);
    const SHADE: ([u8; 4], usize) = ([128, 64, 255, 255], 24);
    const CUBE: ([u8; 4], usize) = ([220, 30, 30, 255], 8);
    fn grouped() -> (Project, Vec<u32>, u32) {
        let (mut p, o) = scene(&[GROUND, SHADE, CUBE]);
        p.graph.set_blend(o[1], 1);
        let g = p.add_group(&o[1..], None);
        (p, o, g)
    }

    #[test]
    fn grouping_changes_nothing_to_the_picture() {
        let (mut p, o) = scene(&[GROUND, SHADE, CUBE, ([10, 90, 200, 128], 16)]);
        p.graph.set_blend(o[1], 1);
        p.graph.set_blend(o[3], 2);
        let was = render_frame(&p, 0, 1.0, false);
        let g = p.add_group(&o[1..], None);
        assert_eq!(render_frame(&p, 0, 1.0, false).data(), was.data());
        // A group in it, and one round it.
        p.add_group(&o[1..3], None);
        assert_eq!(render_frame(&p, 0, 1.0, false).data(), was.data());
        p.add_group(&[g], None);
        assert_eq!(render_frame(&p, 0, 1.0, false).data(), was.data());
        // As the card mixes it.
        assert!(matches!(quick(&p, 0, false, false, &[]), Some(Some(_))));
        // Kept apart, as in older files: the shade is laid flat on the ground.
        let ids: Vec<u32> = p.graph.nodes.iter().filter(|n| n.kind == Kind::Group).map(|n| n.id).collect();
        for i in ids { p.graph.node_mut(i).unwrap().apart = true }
        assert!(p.graph.spread_out(&|_| 1.0).is_none());
        near(px(&p, 20), SHADE.0, "apart");
    }
    #[test]
    fn a_group_fades_over_what_is_below() {
        let (mut p, _, g) = grouped();
        let ground = px(&p, 30);
        let (shade, cube) = (px(&p, 20), px(&p, 2));
        near(shade, [100, 50, 100, 255], "multiplied");
        near(cube, CUBE.0, "over it");
        p.object_mut(g).unwrap().channels[crate::model::OPACITY].default = 50.0;
        let half = |a: [u8; 4]| std::array::from_fn(|i| ((a[i] as u32 + ground[i] as u32) / 2) as u8);
        near(px(&p, 20), half(shade), "shade");
        near(px(&p, 2), half(cube), "cube");
        near(px(&p, 30), ground, "ground");
        assert!(matches!(quick(&p, 0, false, false, &[]), Some(Some(_))));
        p.group_mut(g).unwrap().visible = false;
        near(px(&p, 2), ground, "hidden");
    }
    #[test]
    fn an_effect_after_the_group_leaves_its_modes_alone() {
        // On each layer.
        let (mut p, _, g) = grouped();
        p.graph.add_fx(g, Kind::Gaussian).unwrap();
        let k = p.graph.chain(g).unwrap().fx[0];
        p.graph.node_mut(k).unwrap().params[0].default = 1.0;
        near(px(&p, 16), [100, 50, 100, 255], "the shade still multiplies");
        near(px(&p, 31), GROUND.0, "the ground is not blurred");
        // A shadow has the shape of the cube, not of the shade; what is over it does not change.
        let (mut p, _, g) = grouped();
        let was = [px(&p, 2), px(&p, 20), px(&p, 30)];
        let k = p.graph.add_fx(g, Kind::Shadow).unwrap();
        for (i, v) in [8.0, 0.0, 0.0, 100.0].into_iter().enumerate() { p.graph.node_mut(k).unwrap().params[i].default = v }
        near(px(&p, 2), was[0], "cube");
        near(px(&p, 12), [0, 0, 0, 255], "its shadow");
        near(px(&p, 20), was[1], "the shade");
        near(px(&p, 30), was[2], "no shadow of the shade");
        assert_eq!(quick(&p, 0, false, false, &[]), None, "worked out beforehand");
        assert!(matches!(quick(&p, 0, true, false, &[]), Some(Some(_))));
        // Muted, it does nothing.
        p.graph.node_mut(k).unwrap().muted = true;
        near(px(&p, 12), was[1], "muted");
        // Light is added to the whole.
        let (mut p, _, g) = grouped();
        let k = p.graph.add_fx(g, Kind::Glow).unwrap();
        for (i, v) in [0.0, 0.0, 50.0].into_iter().enumerate() { p.graph.node_mut(k).unwrap().params[i].default = v }
        assert!(px(&p, 2)[0] > 240 && px(&p, 30) == GROUND.0, "{:?}", px(&p, 2));
        near(px(&p, 20), was[1], "the shade does not glow");
    }
    #[test]
    fn the_mode_of_a_group_is_that_of_its_layers_in_normal() {
        let (mut p, _, g) = grouped();
        p.graph.set_blend(g, 2);
        near(px(&p, 20), [100, 50, 100, 255], "the shade keeps its own");
        let screen = |a: u32, b: u32| (255 - (255 - a) * (255 - b) / 255) as u8;
        near(px(&p, 2), [screen(100, 220), screen(50, 30), screen(100, 30), 255], "the cube lights up");
    }
    /// A group with only Normal layers keeps the graph as it is.
    #[test]
    fn plain_groups_cost_nothing() {
        let (mut p, o) = scene(&[GROUND, SHADE, CUBE]);
        let g = p.add_group(&o[1..], None);
        p.graph.add_fx(g, Kind::Gaussian);
        assert!(p.graph.spread_out(&|_| 0.5).is_none());
    }
}

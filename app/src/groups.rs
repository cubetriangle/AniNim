//! Layer groups: folders of layers that are composited together before joining the rest.
//!
//! Layers stay in one flat list, bottom first. A group is a stage object with a name, an opacity
//! and a transform; layers and groups point to the group they are in. The members of a group are
//! always consecutive in the list, so the tree and the list never disagree.
use crate::model::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Group {
    /// Stage object of the group.
    pub obj: u32,
    pub parent: Option<u32>,
    pub visible: bool,
    pub locked: bool,
    /// Every layer inside shows its onion skin.
    pub onion: bool,
    /// Every layer inside stays lit on the light table.
    #[serde(default)]
    pub light: bool,
    pub open: bool,
    /// Number of layers below an empty group.
    #[serde(default)]
    pub slot: usize,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Item { Layer(usize), Group(u32) }

impl Project {
    pub fn group(&self, id: u32) -> Option<&Group> { self.groups.iter().find(|g| g.obj == id) }
    pub fn group_mut(&mut self, id: u32) -> Option<&mut Group> { self.groups.iter_mut().find(|g| g.obj == id) }
    /// Group an object (layer or group) is directly in.
    pub fn group_of(&self, obj: u32) -> Option<u32> {
        match self.group(obj) { Some(g) => g.parent, None => self.columns.iter().find(|c| c.obj == obj)?.group }
    }
    /// Groups around an object, the innermost first.
    pub fn around(&self, obj: u32) -> Vec<u32> {
        let mut v = vec![];
        let mut g = self.group_of(obj);
        while let Some(i) = g.filter(|i| !v.contains(i)) { v.push(i); g = self.group(i).and_then(|g| g.parent) }
        v
    }
    /// Layers of a group and of the groups inside it, bottom first.
    pub fn members(&self, id: u32) -> Vec<usize> { (0..self.columns.len()).filter(|c| self.around(self.columns[*c].obj).contains(&id)).collect() }
    fn all(&self, obj: u32, f: impl Fn(&Group) -> bool) -> bool { self.around(obj).iter().all(|g| self.group(*g).is_none_or(&f)) }
    /// What a layer really is once its groups have had their say.
    pub fn shown(&self, col: usize) -> bool { self.columns.get(col).is_some_and(|c| c.visible && self.all(c.obj, |g| g.visible)) }
    pub fn frozen(&self, col: usize) -> bool { self.columns.get(col).is_some_and(|c| c.locked || !self.all(c.obj, |g| !g.locked)) }
    pub fn skinned(&self, col: usize) -> bool { self.columns.get(col).is_some_and(|c| c.onion || !self.all(c.obj, |g| !g.onion)) }
    /// Lit on the light table: the active layer, the members of the active group, and groups kept lit.
    pub fn lit(&self, col: usize, active: u32) -> bool {
        self.columns.get(col).is_some_and(|c| c.obj == active || self.around(c.obj).contains(&active) || !self.all(c.obj, |g| !g.light))
    }
    /// Opacity of every group around an object.
    pub fn group_opacity(&self, obj: u32, f: f32) -> f32 { self.around(obj).iter().map(|g| self.opacity(*g, f)).product() }

    /// Where an item sits among the layers: its lowest layer, or the stored place of an empty group.
    fn rank(&self, i: Item) -> (usize, usize) {
        match i {
            Item::Layer(c) => (c, 1),
            Item::Group(g) => match self.members(g).first() {
                Some(c) => (*c, 0),
                // Below the layer that has the same number; among empty groups, the older one first.
                None => (self.group(g).map_or(0, |x| x.slot.min(self.columns.len())), 0),
            },
        }
    }
    /// What a group (or the scene) directly holds, bottom first.
    pub fn items(&self, parent: Option<u32>) -> Vec<Item> {
        let layers = (0..self.columns.len()).filter(|c| self.columns[*c].group == parent).map(Item::Layer);
        let mut v: Vec<Item> = layers.chain(self.groups.iter().filter(|g| g.parent == parent).map(|g| Item::Group(g.obj))).collect();
        v.sort_by_key(|i| self.rank(*i));
        v
    }
    /// Every layer and group from the top down, with its depth, as the timeline lists them.
    pub fn tree(&self) -> Vec<(Item, usize)> {
        fn go(p: &Project, parent: Option<u32>, depth: usize, out: &mut Vec<(Item, usize)>) {
            for i in p.items(parent).into_iter().rev() {
                out.push((i, depth));
                if let (Item::Group(g), true) = (i, depth < 32) { go(p, Some(g), depth + 1, out) }
            }
        }
        let mut v = vec![];
        go(self, None, 0, &mut v);
        v
    }
    /// Bring the list, the groups and the node graph back in agreement after any change.
    pub fn tidy(&mut self) {
        if self.groups.is_empty() && self.columns.iter().all(|c| c.group.is_none()) { return }
        // Links to groups that are gone, or that would contain themselves.
        let ids: Vec<u32> = self.groups.iter().map(|g| g.obj).collect();
        for c in &mut self.columns { c.group = c.group.filter(|g| ids.contains(g)) }
        for i in 0..self.groups.len() {
            let (me, mut up, mut n) = (self.groups[i].obj, self.groups[i].parent, 0);
            while let Some(g) = up.filter(|g| *g != me && n < 64) { up = self.group(g).and_then(|g| g.parent); n += 1 }
            let parent = self.groups[i].parent;
            if up.is_some() || parent.is_some_and(|p| !ids.contains(&p)) { self.groups[i].parent = None }
        }
        let order: Vec<u32> = self.tree().into_iter().rev().filter_map(|(i, _)| match i { Item::Layer(c) => Some(self.columns[c].obj), _ => None }).collect();
        self.columns.sort_by_key(|c| order.iter().position(|o| *o == c.obj));
        for i in 0..self.groups.len() { if let Some(c) = self.members(self.groups[i].obj).first() { self.groups[i].slot = *c } }
        self.restack();
    }
    /// Rewire the blends of the node graph to follow the tree.
    fn restack(&mut self) {
        let list = |p: &Project, g: Option<u32>| -> Vec<u32> { p.items(g).into_iter().map(|i| match i { Item::Layer(c) => p.columns[c].obj, Item::Group(g) => g }).collect() };
        let stacks: Vec<(Option<u32>, Vec<u32>)> = std::iter::once(None).chain(self.groups.iter().map(|g| Some(g.obj))).map(|g| (g, list(self, g))).collect();
        self.graph.restack(&stacks);
    }
    /// New group around some layers and groups, in the place of the topmost one. With nothing
    /// given, an empty one above the layer `above`.
    pub fn add_group(&mut self, objs: &[u32], above: Option<u32>) -> u32 {
        let n = self.groups.len() + 1;
        let id = self.add_object(format!("Group{n}"), ObjKind::Group);
        self.graph.add_group(id);
        let top = objs.last().copied().or(above);
        let parent = top.and_then(|o| self.group_of(o));
        let slot = match top { Some(o) => self.top_of(o) + 1, None => self.columns.len() };
        self.groups.push(Group { obj: id, parent, visible: true, locked: false, onion: false, light: false, open: true, slot });
        if objs.is_empty() { self.tidy() } else { self.arrange(objs, slot, Some(id)) }
        id
    }
    /// Highest layer of an item.
    pub fn top_of(&self, obj: u32) -> usize { if self.group(obj).is_some() { self.members(obj).last().copied().unwrap_or_else(|| self.group(obj).map_or(0, |g| g.slot)) } else { self.column_of(obj).unwrap_or(0) } }
    /// Move layers and groups in front of the layer at `to` (counted before the move), inside a group.
    pub fn arrange(&mut self, objs: &[u32], to: usize, group: Option<u32>) {
        // A group never goes inside itself.
        let objs: Vec<u32> = objs.iter().copied().filter(|o| group.is_none_or(|g| g != *o && !self.around(g).contains(o))).collect();
        // Members of a moving group travel with it, and keep their own place in it.
        let heads: Vec<u32> = objs.iter().copied().filter(|o| !self.around(*o).iter().any(|g| objs.contains(g))).collect();
        let moving: Vec<u32> = self.columns.iter().map(|c| c.obj).filter(|o| heads.contains(o) || self.around(*o).iter().any(|g| heads.contains(g))).collect();
        let to = to.min(self.columns.len());
        let (below, above) = self.columns.split_at(to);
        let rest = |l: &[crate::loop_tool::Column]| l.iter().map(|c| c.obj).filter(|o| !moving.contains(o)).collect::<Vec<_>>();
        let place = rest(below).len();
        let order = [rest(below), moving.clone(), rest(above)].concat();
        let plain = self.groups.is_empty();
        if plain {
            // Without groups, layers trade places one by one, which keeps custom wiring.
            for (i, o) in order.iter().enumerate() {
                let Some(mut j) = self.column_of(*o) else { continue };
                while j > i { self.swap_columns(j - 1, j); j -= 1 }
            }
            return;
        }
        self.columns.sort_by_key(|c| order.iter().position(|o| *o == c.obj));
        for o in &heads {
            if let Some(g) = self.group_mut(*o) { g.parent = group; g.slot = place } else if let Some(c) = self.columns.iter_mut().find(|c| c.obj == *o) { c.group = group }
        }
        self.tidy();
    }
    /// The timeline takes the order of the merges, once it was changed there by hand.
    pub fn follow_graph(&mut self) {
        let obj = |p: &Project, i: Item| match i { Item::Layer(c) => p.columns[c].obj, Item::Group(g) => g };
        let mut lists = std::collections::HashMap::new();
        let mut same = true;
        for g in std::iter::once(None).chain(self.groups.iter().map(|g| Some(g.obj))) {
            let was: Vec<u32> = self.items(g).into_iter().map(|i| obj(self, i)).collect();
            let mut drawn = self.graph.drawn(g);
            drawn.retain(|o| was.contains(o));
            let mut next = drawn.iter().copied();
            // What the picture does not show keeps its place.
            let now: Vec<u32> = was.iter().map(|o| if drawn.contains(o) { next.next().unwrap_or(*o) } else { *o }).collect();
            same &= now == was;
            lists.insert(g, now);
        }
        if same { return }
        fn go(p: &mut Project, lists: &std::collections::HashMap<Option<u32>, Vec<u32>>, g: Option<u32>, depth: usize, order: &mut Vec<u32>) {
            for o in lists.get(&g).cloned().unwrap_or_default() {
                match p.group_mut(o) { Some(x) => { x.slot = order.len(); if depth < 64 { go(p, lists, Some(o), depth + 1, order) } } None => order.push(o) }
            }
        }
        let mut order = vec![];
        go(self, &lists, None, 0, &mut order);
        self.columns.sort_by_key(|c| order.iter().position(|o| *o == c.obj).unwrap_or(usize::MAX));
        self.tidy();
        self.graph.in_rows();
    }
    /// One step up or down. Passing the edge of a group goes in or out of it.
    pub fn nudge(&mut self, obj: u32, up: bool) {
        let group = self.group_of(obj);
        let list = self.items(group);
        let Some(i) = list.iter().position(|x| match x { Item::Layer(c) => self.columns[*c].obj == obj, Item::Group(g) => *g == obj }) else { return };
        let next = if up { list.get(i + 1) } else { i.checked_sub(1).and_then(|i| list.get(i)) };
        match (next.copied(), group) {
            (Some(Item::Layer(c)), _) => self.arrange(&[obj], if up { c + 1 } else { c }, group),
            (Some(Item::Group(g)), _) => {
                let m = self.members(g);
                let at = if up { m.first().copied() } else { m.last().map(|c| c + 1) };
                let at = at.unwrap_or(self.group(g).map_or(0, |g| g.slot));
                self.arrange(&[obj], at, Some(g));
            }
            (None, Some(g)) => {
                let m = self.members(g);
                let at = if up { m.last().map_or(0, |c| c + 1) } else { m.first().copied().unwrap_or(0) };
                let out = self.group_of(g);
                self.arrange(&[obj], at, out);
            }
            (None, None) => {}
        }
    }
    /// Remove a group and keep what it holds.
    pub fn ungroup(&mut self, id: u32) {
        let up = self.group_of(id);
        for c in &mut self.columns { if c.group == Some(id) { c.group = up } }
        for g in &mut self.groups { if g.parent == Some(id) { g.parent = up } }
        self.groups.retain(|g| g.obj != id);
        // Without any group left the stack still has to be rewired once.
        if self.groups.is_empty() { self.restack() } else { self.tidy() }
        // The nodes go last: while they are there, effects placed below the group stay below it.
        self.graph.remove_layer(id);
        self.remove_object(id);
    }
    /// Remove a group with everything in it.
    pub fn remove_group(&mut self, id: u32) {
        for o in self.members(id).into_iter().map(|c| self.columns[c].obj).collect::<Vec<_>>() { if let Some(c) = self.column_of(o) { self.remove_column(c) } }
        for g in self.groups.iter().map(|g| g.obj).filter(|g| self.around(*g).contains(&id)).collect::<Vec<_>>() { self.ungroup(g) }
        self.ungroup(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::render_frame;
    /// Layers filled with one colour, bottom first.
    fn scene(colors: &[[u8; 4]]) -> (Project, Vec<u32>) {
        let mut p = Project::new();
        (p.width, p.height) = (8, 8);
        p.remove_column(0);
        for c in colors {
            let i = p.add_column(LevelKind::Raster);
            let r = p.ensure_drawing(i, 0, false).unwrap().edit_raster().unwrap();
            r.px.edit().chunks_exact_mut(4).for_each(|d| d.copy_from_slice(c));
        }
        let o = p.columns.iter().map(|c| c.obj).collect();
        (p, o)
    }
    fn px(p: &Project) -> [u8; 4] { let c = render_frame(p, 0, 1.0, true).pixel(4, 4).unwrap(); [c.red(), c.green(), c.blue(), c.alpha()] }
    const R: [u8; 4] = [255, 0, 0, 255];
    const G: [u8; 4] = [0, 255, 0, 255];
    const B: [u8; 4] = [0, 0, 255, 255];
    fn names(p: &Project) -> Vec<u32> { p.columns.iter().map(|c| c.obj).collect() }

    #[test]
    fn members_blend_together_before_the_scene() {
        let (mut p, o) = scene(&[R, G, B]);
        let g = p.add_group(&o[1..], None);
        assert_eq!(px(&p), B, "a plain group changes nothing");
        p.object_mut(g).unwrap().channels[OPACITY].default = 50.0;
        // Green and blue first become blue, then half of it covers the red.
        let c = px(&p);
        assert!(c[0].abs_diff(128) < 3 && c[1] < 3 && c[2].abs_diff(128) < 3, "{c:?}");
        p.object_mut(g).unwrap().channels[OPACITY].default = 100.0;
        p.graph.set_blend(g, 1);
        assert_eq!(px(&p), [0, 0, 0, 255], "red multiplied by blue");
        p.group_mut(g).unwrap().visible = false;
        assert_eq!(px(&p), R);
        p.group_mut(g).unwrap().visible = true;
        p.graph.set_blend(g, 0);
        let fx = p.graph.add_fx(g, crate::node_fx::Kind::Invert);
        assert!(fx.is_some() && px(&p) == [255, 255, 0, 255], "effects apply to the whole group: {:?}", px(&p));
    }
    #[test]
    fn nesting_moving_and_ungrouping_keep_the_picture() {
        let (mut p, o) = scene(&[R, G, B, [255, 255, 0, 255]]);
        let inner = p.add_group(&[o[1], o[2]], None);
        let outer = p.add_group(&[inner, o[3]], None);
        assert_eq!((p.group_of(inner), p.group_of(o[3]), p.group_of(o[1])), (Some(outer), Some(outer), Some(inner)));
        assert_eq!(p.around(o[1]), [inner, outer]);
        assert_eq!(names(&p), o);
        assert_eq!(px(&p), [255, 255, 0, 255]);
        assert_eq!(p.tree().len(), 6);
        // A group cannot be put inside itself.
        p.arrange(&[outer], 0, Some(inner));
        assert_eq!(p.group_of(outer), None);
        // The yellow layer leaves and goes to the bottom: blue is now on top.
        p.arrange(&[o[3]], 0, None);
        assert_eq!(names(&p), [o[3], o[0], o[1], o[2]]);
        assert_eq!(px(&p), B);
        // The whole group goes under everything.
        p.arrange(&[outer], 0, None);
        assert_eq!(names(&p), [o[1], o[2], o[3], o[0]]);
        assert_eq!(px(&p), R);
        p.ungroup(outer);
        assert_eq!((p.group_of(inner), px(&p)), (None, R));
        p.ungroup(inner);
        assert!(p.groups.is_empty() && p.graph.plain_stack(&|_| false) == Some(vec![o[1], o[2], o[3], o[0]]), "back to a plain stack");
        assert!(!p.graph.nodes.iter().any(|n| n.kind == crate::node_fx::Kind::Group));
    }
    #[test]
    fn removing_a_group_or_all_its_layers() {
        let (mut p, o) = scene(&[R, G, B]);
        let g = p.add_group(&o[1..], None);
        for k in [o[1], o[2]] { let c = p.column_of(k).unwrap(); p.remove_column(c) }
        assert_eq!((px(&p), p.members(g).len()), (R, 0), "an empty group shows nothing");
        p.arrange(&[o[0]], 1, Some(g));
        assert_eq!(px(&p), R);
        let (mut p, o) = scene(&[R, G, B]);
        let g = p.add_group(&o[1..], None);
        let h = p.add_group(&[o[2]], None);
        assert_eq!(p.group_of(h), Some(g));
        p.remove_group(g);
        assert!(p.groups.is_empty() && names(&p) == [o[0]] && px(&p) == R);
        let g = p.add_group(&[], Some(o[0]));
        assert_eq!(p.tree(), [(Item::Group(g), 0), (Item::Layer(0), 0)], "an empty group sits above its layer");
        p.add_column(LevelKind::Vector);
        assert_eq!(p.columns.len(), 2);
    }
    #[test]
    fn visibility_lock_onion_and_light_are_inherited() {
        let (mut p, o) = scene(&[R, G, B]);
        for c in &mut p.columns { c.onion = false }
        let i = p.add_group(&[o[1]], None);
        let g = p.add_group(&[i, o[2]], None);
        p.group_mut(g).unwrap().locked = true;
        assert!(p.frozen(1) && p.frozen(2) && !p.frozen(0) && !p.columns[1].locked);
        p.group_mut(i).unwrap().onion = true;
        assert!(p.skinned(1) && !p.skinned(2));
        assert!(p.lit(1, g) && p.lit(2, g) && !p.lit(0, g) && p.lit(0, o[0]) && !p.lit(1, o[0]));
        p.group_mut(g).unwrap().light = true;
        assert!(p.lit(1, o[0]));
        p.group_mut(g).unwrap().visible = false;
        assert!(!p.shown(1) && p.shown(0));
    }
    #[test]
    fn nudging_walks_in_and_out_of_groups() {
        let (mut p, o) = scene(&[R, G, B]);
        let g = p.add_group(&[o[1]], None);
        p.nudge(o[0], true);
        assert_eq!((p.group_of(o[0]), names(&p)), (Some(g), o.clone()), "into the group from below");
        p.nudge(o[0], true);
        assert_eq!(names(&p), [o[1], o[0], o[2]]);
        p.nudge(o[0], true);
        assert_eq!((p.group_of(o[0]), names(&p)), (None, vec![o[1], o[0], o[2]]), "out of it at the top");
        p.nudge(g, true);
        assert_eq!(names(&p), [o[0], o[1], o[2]]);
    }
    #[test]
    fn moving_a_group_moves_what_it_holds() {
        let (mut p, o) = scene(&[R]);
        let g = p.add_group(&o, None);
        p.object_mut(g).unwrap().channels[POS_X].default = 8.0;
        assert_eq!(px(&p), [255, 255, 255, 255]);
        let at = |p: &Project| p.world(o[0], 0.0).apply(0.0, 0.0);
        assert_eq!(at(&p), (8.0, 0.0));
        let h = p.add_group(&[g], None);
        p.object_mut(h).unwrap().channels[POS_Y].default = 3.0;
        assert_eq!(at(&p), (8.0, 3.0));
    }
    #[test]
    fn custom_effects_between_layers_survive_regrouping() {
        let (mut p, o) = scene(&[R, G, B]);
        // An adjustment over the first two layers.
        let top = p.graph.chain(o[2]).unwrap().end.unwrap();
        let low = p.graph.add(crate::node_fx::Kind::Merge, [0.0; 2]);
        let fx = p.graph.add(crate::node_fx::Kind::Invert, [0.0; 2]);
        for l in p.graph.slot_links(top.to).into_iter().take(2) { p.graph.unlink(|x| x.from == l.from); p.graph.connect(l.from, 0, low, p.graph.slots(low)); }
        assert!(p.graph.connect(low, 0, fx, 0) && p.graph.connect(fx, 0, top.to, 0));
        // And one over the whole picture.
        let out = p.graph.output().unwrap();
        let l = p.graph.source(out, 0).unwrap();
        let last = p.graph.add(crate::node_fx::Kind::Gaussian, [0.0; 2]);
        assert!(p.graph.splice(last, l));
        let before = px(&p);
        let g = p.add_group(&[o[2]], None);
        assert_eq!(px(&p), before);
        assert_eq!(p.graph.source(out, 0).unwrap().from, last, "still last");
        p.ungroup(g);
        assert_eq!(px(&p), before);
        assert!(p.graph.source(fx, 0).is_some() && p.graph.links.iter().any(|l| l.from == fx));
    }
    #[test]
    fn any_sequence_of_edits_stays_consistent() {
        let (mut p, _) = scene(&[R, G, B, R, G, B]);
        let mut seed = 7u32;
        let mut rnd = |n: usize| { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; seed as usize % n.max(1) };
        for step in 0..300 {
            let all: Vec<u32> = p.columns.iter().map(|c| c.obj).chain(p.groups.iter().map(|g| g.obj)).collect();
            let a = all[rnd(all.len())];
            match rnd(6) {
                0 if p.groups.len() < 6 => { p.add_group(&[a], None); }
                1 => { let gs: Vec<u32> = p.groups.iter().map(|g| g.obj).collect(); if !gs.is_empty() { p.ungroup(gs[rnd(gs.len())]) } }
                2 => p.nudge(a, rnd(2) == 0),
                _ => {
                    let g = if p.groups.is_empty() || rnd(3) == 0 { None } else { Some(p.groups[rnd(p.groups.len())].obj) };
                    let to = rnd(p.columns.len() + 1);
                    p.arrange(&[a], to, g);
                }
            }
            assert_eq!((p.columns.len(), p.tree().len()), (6, 6 + p.groups.len()), "step {step}");
            for g in &p.groups {
                let m = p.members(g.obj);
                assert!(m.windows(2).all(|w| w[1] == w[0] + 1), "step {step}: members stay together");
            }
            // The graph shows the topmost layer, wherever it is.
            let top = p.columns.last().unwrap().obj;
            let want = match p.drawing(p.column_of(top).unwrap(), 0).unwrap() { Drawing::Raster(r) => [r.px[0], r.px[1], r.px[2], 255], _ => panic!() };
            assert_eq!(px(&p), want, "step {step}");
            assert!(p.graph.plain_stack(&|_| true) == Some(names(&p)), "step {step}: the graph follows the list");
        }
        let q: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert!(q.groups == p.groups && q.columns == p.columns);
    }
}

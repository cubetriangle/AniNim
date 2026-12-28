//! Whole layers and groups copied, cut, pasted and duplicated from the layer list.
//!
//! A copied layer takes everything with it: its drawings, its keys, its effects, its blend mode
//! and its parent. Its drawings are its own: editing the copy never touches the original.
use crate::app::Studio;
use crate::groups::Group;
use crate::loop_tool::Column;
use crate::model::*;
use crate::node_fx::{Kind, Link, Node};
use crate::timeline::{keep_active, selected_layers, Held};
use std::collections::BTreeMap;

/// The effects of a layer and its blend mode, with what else feeds them.
#[derive(Clone)]
struct Fx { layer: u32, muted: bool, apart: bool, fx: Vec<Node>, mode: usize, feeds: Vec<Link> }
#[derive(Clone)]
struct Layer { column: Column, level: Level, object: StageObject, fx: Fx }
#[derive(Clone)]
struct Folder { group: Group, object: StageObject, fx: Fx }

/// Layers bottom first, and groups with the outer ones before those inside.
#[derive(Clone, Default)]
pub struct Clip { layers: Vec<Layer>, groups: Vec<Folder>,
    /// Links the cut undid: child, hook, former parent and the parent it was left with.
    kids: Vec<(u32, Option<u32>, u32, Option<u32>)>,
    /// Copied from the scene that is open: what was not copied along can still be linked to.
    here: bool }
impl Clip {
    pub fn is_empty(&self) -> bool { self.layers.is_empty() && self.groups.is_empty() }
    fn objects(&self) -> impl Iterator<Item = u32> + '_ { self.groups.iter().map(|g| g.group.obj).chain(self.layers.iter().map(|l| l.column.obj)) }
    /// Another scene is opened: numbers no longer mean the same things.
    pub fn leave(&mut self) { self.here = false; self.kids.clear() }
}

fn effects(p: &Project, obj: u32) -> Fx {
    let g = &p.graph;
    let Some(c) = g.chain(obj) else { return Fx { layer: 0, muted: false, apart: false, fx: vec![], mode: 0, feeds: vec![] } };
    // The image itself goes through the Background or the Foreground of a Blend.
    let main = |l: &Link| l.input < if g.node(l.to).is_some_and(|n| n.kind == Kind::Blend) { 2 } else { 1 };
    // Laid over another by a Blend, the copy keeps its mask and its fading.
    let fx: Vec<u32> = c.fx.iter().copied().chain(c.blend.filter(|b| g.links.iter().any(|l| l.to == *b && l.input > 1) || g.node(*b).is_some_and(|n| n.muted || n.params.iter().any(|p| p.animated() || p.default < 100.0)))).collect();
    let feeds = g.links.iter().copied().filter(|l| fx.contains(&l.to) && !main(l)).collect();
    Fx { layer: c.layer, muted: g.node(c.layer).is_some_and(|n| n.muted), apart: g.node(c.layer).is_some_and(|n| n.apart), fx: fx.iter().filter_map(|n| g.node(*n).cloned()).collect(), mode: g.blend_of(obj).unwrap_or(0), feeds }
}
/// What the layer list has selected: a group with all it holds, or the selected layers.
fn take(st: &Studio) -> Clip {
    let p = &st.project;
    let mut clip = Clip { here: true, ..Default::default() };
    let objs = if p.group(st.obj).is_some() {
        let mut inside: Vec<&Group> = p.groups.iter().filter(|g| g.obj == st.obj || p.around(g.obj).contains(&st.obj)).collect();
        inside.sort_by_key(|g| p.around(g.obj).len());
        clip.groups = inside.into_iter().filter_map(|g| Some(Folder { group: g.clone(), object: p.object(g.obj)?.clone(), fx: effects(p, g.obj) })).collect();
        p.members(st.obj).into_iter().map(|c| p.columns[c].obj).collect()
    } else { selected_layers(st) };
    clip.layers = objs.into_iter().filter_map(|o| {
        let column = p.columns.get(p.column_of(o)?)?.clone();
        Some(Layer { level: p.levels.get(&column.level)?.clone(), object: p.object(o)?.clone(), fx: effects(p, o), column })
    }).collect();
    clip
}
fn count(c: &Clip) -> String {
    if c.groups.is_empty() { format!("{} layer{}", c.layers.len(), if c.layers.len() > 1 { "s" } else { "" }) } else { "Group".into() }
}
pub fn copy(st: &mut Studio) {
    let clip = take(st);
    if clip.is_empty() { return }
    st.status = format!("{} copied", count(&clip));
    st.sheet.layer_clip = clip;
    st.sheet.held(Held::Layers);
}
pub fn cut(st: &mut Studio) {
    copy(st);
    if st.sheet.layer_clip.is_empty() { return }
    let gone: Vec<u32> = st.sheet.layer_clip.objects().collect();
    let mut kids: Vec<_> = st.project.objects.iter().filter(|o| !gone.contains(&o.id)).filter_map(|o| Some((o.id, o.parent_hook, o.parent.filter(|p| gone.contains(p))?))).collect();
    crate::timeline::delete_layers(st);
    st.sheet.layer_clip.kids = kids.drain(..).map(|(k, h, p)| (k, h, p, st.project.object(k).and_then(|o| o.parent))).collect();
    st.status = format!("{} cut", count(&st.sheet.layer_clip));
}
/// Above the active layer, in its group; above the active group, beside it.
pub fn paste(st: &mut Studio) {
    let clip = st.sheet.layer_clip.clone();
    if clip.is_empty() { return }
    let col = st.col;
    put(st, &clip, col);
    // The links are given back once: a second paste is a copy like any other.
    st.sheet.layer_clip.kids.clear();
    st.status = format!("{} pasted", count(&clip));
}
/// Copies of the selection, just above it. What was copied before stays copied.
pub fn duplicate(st: &mut Studio) {
    let clip = take(st);
    if clip.is_empty() { return }
    let top = clip.layers.iter().filter_map(|l| st.project.column_of(l.column.obj)).max().unwrap_or(st.col);
    put(st, &clip, top);
    st.status = format!("{} duplicated", count(&clip));
}
/// The name itself when nothing has it, else "name copy", "name copy 2"…
fn free_name(p: &Project, name: &str) -> String {
    let taken = |n: &str| p.objects.iter().any(|o| o.name == n);
    if !taken(name) { return name.into() }
    let base = name.rsplit_once(" copy").filter(|(b, n)| !b.is_empty() && (n.is_empty() || n.trim_start().parse::<u32>().is_ok())).map_or(name, |s| s.0);
    std::iter::once(format!("{base} copy")).chain((2..).map(|i| format!("{base} copy {i}"))).find(|n| !taken(n)).unwrap_or_default()
}
fn put(st: &mut Studio, clip: &Clip, col: usize) {
    let (mut at, mut into) = (0, None);
    if let Some(g) = st.project.group(st.obj).map(|g| g.obj) {
        at = st.project.top_of(g) + !st.project.members(g).is_empty() as usize;
        into = st.project.group_of(g);
    } else if let Some(c) = st.project.columns.get(col) { (at, into) = (col + 1, c.group) }
    let mut heads = vec![];
    keep_active(st, |p| {
        // Old object to new.
        let mut ids: BTreeMap<u32, u32> = BTreeMap::new();
        for g in &clip.groups {
            let id = p.add_object(free_name(p, &g.object.name), ObjKind::Group);
            p.graph.add_group(id);
            let parent = g.group.parent.and_then(|o| ids.get(&o).copied());
            if parent.is_none() { heads.push(id) }
            p.groups.push(Group { obj: id, parent, slot: at, ..g.group.clone() });
            ids.insert(g.group.obj, id);
        }
        for l in &clip.layers {
            let name = free_name(p, &l.object.name);
            let c = p.add_column(l.level.kind);
            let (obj, level) = (p.columns[c].obj, p.columns[c].level);
            let group = l.column.group.and_then(|g| ids.get(&g).copied());
            if group.is_none() { heads.push(obj) }
            p.columns[c] = Column { obj, level, group, ..l.column.clone() };
            p.levels.insert(level, Level { name: name.clone(), ..l.level.clone() });
            if let Some(o) = p.object_mut(obj) { o.name = name }
            ids.insert(l.column.obj, obj);
        }
        for o in clip.groups.iter().map(|g| &g.object).chain(clip.layers.iter().map(|l| &l.object)) {
            // The parent copied along, or the same one as the original.
            let parent = o.parent.and_then(|q| ids.get(&q).copied().or_else(|| (clip.here && p.object(q).is_some()).then_some(q)));
            if let Some(n) = p.object_mut(ids[&o.id]) {
                *n = StageObject { id: n.id, name: std::mem::take(&mut n.name), parent, parent_hook: o.parent_hook.filter(|_| parent.is_some()), ..o.clone() };
            }
        }
        for (kid, hook, was, left) in &clip.kids {
            let Some(to) = ids.get(was).copied().filter(|to| p.can_parent(*kid, *to)) else { continue };
            if let Some(o) = p.object_mut(*kid).filter(|o| o.parent == *left) { (o.parent, o.parent_hook) = (Some(to), *hook) }
        }
        p.arrange(&heads, at, into);
        // Effects last, once the layers are in their place.
        let mut nodes: BTreeMap<u32, u32> = BTreeMap::new();
        let all = || clip.groups.iter().map(|g| (g.group.obj, &g.fx)).chain(clip.layers.iter().map(|l| (l.column.obj, &l.fx)));
        for (old, fx) in all() {
            let obj = ids[&old];
            for n in &fx.fx { if let Some(id) = p.graph.add_fx(obj, n.kind) { nodes.insert(n.id, id); settle(p, id, n) } }
            let Some(c) = p.graph.chain(obj) else { continue };
            nodes.insert(fx.layer, c.layer);
            if let Some(n) = p.graph.node_mut(c.layer) { (n.muted, n.apart) = (fx.muted, fx.apart) }
            p.graph.set_blend(obj, fx.mode);
        }
        for l in all().flat_map(|(_, fx)| &fx.feeds) {
            let from = nodes.get(&l.from).copied().or(clip.here.then_some(l.from));
            if let (Some(from), Some(to)) = (from, nodes.get(&l.to)) { p.graph.connect(from, l.out, *to, l.input); }
        }
    });
    let g = &st.project;
    if let Some(id) = heads.first().copied().filter(|o| g.group(*o).is_some()) { st.select_group(id) }
    else if let Some(c) = heads.last().and_then(|o| g.column_of(*o)) {
        st.select_column(c);
        st.sheet.layers = heads.iter().copied().collect();
    }
    st.sheet.picked = heads;
    st.sheet.keys.clear();
    st.sheet.layer_focus = true;
}
fn settle(p: &mut Project, id: u32, from: &Node) {
    if let Some(n) = p.graph.node_mut(id) { (n.muted, n.blend, n.params) = (from.muted, from.blend, from.params.clone()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::render_frame;
    /// Three raster layers filled with a colour, bottom first.
    fn scene() -> (Studio, Vec<u32>) {
        let mut st = Studio::new();
        let p = &mut st.project;
        (p.width, p.height) = (8, 8);
        p.remove_column(0);
        for c in [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255u8]] {
            let i = p.add_column(LevelKind::Raster);
            p.ensure_drawing(i, 0, false).unwrap().edit_raster().unwrap().px.edit().chunks_exact_mut(4).for_each(|d| d.copy_from_slice(&c));
        }
        let o = p.columns.iter().map(|c| c.obj).collect();
        st.select_column(0);
        (st, o)
    }
    fn picture(st: &Studio) -> Vec<u8> { render_frame(&st.project, 0, 1.0, true).data().to_vec() }
    fn pick(st: &mut Studio, objs: &[u32]) {
        let c = st.project.column_of(*objs.last().unwrap()).unwrap();
        st.select_column(c);
        st.sheet.layers = objs.iter().copied().collect();
    }
    fn names(st: &Studio) -> Vec<String> { st.project.columns.iter().map(|c| st.project.name_of(c.obj).to_string()).collect() }

    #[test]
    fn a_duplicate_has_everything_and_is_independent() {
        let (mut st, o) = scene();
        let blur = crate::node_fx::all().into_iter().find(|k| k.spec().name.contains("Blur")).unwrap();
        let n = st.project.graph.add_fx(o[1], blur).unwrap();
        st.project.graph.node_mut(n).unwrap().muted = true;
        st.project.graph.set_blend(o[1], 3);
        st.project.object_mut(o[1]).unwrap().channels[POS_X].set_key(5.0, 40.0);
        crate::timeline::parent_all(&mut st, &[o[1]], Some(o[0]));
        pick(&mut st, &[o[1]]);
        duplicate(&mut st);
        assert_eq!(names(&st).len(), 4);
        let new = st.project.columns[2].obj;
        assert_eq!(st.obj, new, "just above the original, and active");
        assert!(st.project.name_of(new).ends_with(" copy"));
        let g = &st.project.graph;
        let c = g.chain(new).unwrap();
        assert!(c.fx.len() == 1 && c.fx[0] != n && g.node(c.fx[0]).unwrap().muted);
        assert_eq!(g.blend_of(new), Some(3));
        let ob = st.project.object(new).unwrap();
        assert_eq!((ob.parent, ob.channels[POS_X].eval(5.0)), (Some(o[0]), 40.0), "same parent, same keys");
        // Drawing on the copy leaves the original alone.
        st.project.drawing_mut(2, 0).unwrap().edit_raster().unwrap().px.edit().fill(9);
        let px = |c| match st.project.drawing(c, 0) { Some(Drawing::Raster(r)) => r.at(1, 1), _ => panic!() };
        assert_eq!((px(1), px(2)), ([0, 255, 0, 255], [9; 4]));
        duplicate(&mut st);
        assert!(names(&st)[3].ends_with(" copy 2"));
    }
    #[test]
    fn cut_and_paste_moves_layers_with_their_links() {
        let (mut st, o) = scene();
        // The top layer follows the bottom one.
        crate::timeline::parent_all(&mut st, &[o[2]], Some(o[0]));
        let before = names(&st);
        pick(&mut st, &[o[0]]);
        cut(&mut st);
        assert_eq!(st.project.columns.len(), 2);
        assert!(st.project.object(o[2]).unwrap().parent.is_none());
        pick(&mut st, &[o[1]]);
        paste(&mut st);
        assert_eq!(names(&st), [before[1].clone(), before[0].clone(), before[2].clone()], "a moved layer keeps its name");
        assert_eq!(st.project.object(o[2]).unwrap().parent, Some(st.obj), "and what followed it follows it again");
        let one = st.obj;
        paste(&mut st);
        assert_eq!(st.project.object(o[2]).unwrap().parent, Some(one), "a second paste is a plain copy");
        // Copied together, they stay linked together.
        pick(&mut st, &[one, o[2]]);
        duplicate(&mut st);
        let new: Vec<u32> = selected_layers(&st);
        assert_eq!(new.len(), 2);
        assert!(new.iter().any(|n| st.project.object(*n).unwrap().parent.is_some_and(|p| new.contains(&p))));
    }
    #[test]
    fn groups_are_copied_whole_and_the_picture_holds() {
        let (mut st, o) = scene();
        let p = &mut st.project;
        let inner = p.add_group(&[o[0]], None);
        let outer = p.add_group(&[inner, o[1]], None);
        st.select_group(outer);
        let before = picture(&st);
        duplicate(&mut st);
        let p = &st.project;
        assert_eq!((p.groups.len(), p.columns.len()), (4, 5));
        assert!(st.obj != outer && p.members(st.obj).len() == 2 && p.group_of(st.obj).is_none());
        assert_eq!(p.members(outer), [0, 1], "the original is as it was");
        assert_eq!(picture(&st), before, "the blue layer is still on top");
        // Emptied, then pasted back.
        for _ in 0..2 { cut(&mut st); if st.project.group(outer).is_some() { st.select_group(outer) } }
        assert!(st.project.groups.is_empty() && st.project.columns.len() == 1);
        paste(&mut st);
        assert_eq!((st.project.groups.len(), st.project.columns.len()), (2, 3));
        // Inside a group, a copy stays inside.
        let m = st.project.columns[1].obj;
        let g = st.project.group_of(m);
        pick(&mut st, &[m]);
        duplicate(&mut st);
        assert!(g.is_some() && st.project.group_of(st.obj) == g);
    }
    #[test]
    fn a_layer_goes_to_another_scene() {
        let (mut st, o) = scene();
        crate::timeline::parent_all(&mut st, &[o[1]], Some(o[0]));
        pick(&mut st, &[o[1]]);
        copy(&mut st);
        st.project = Project::new();
        crate::timeline::new_scene(&mut st);
        st.select_column(0);
        paste(&mut st);
        assert_eq!(st.project.columns.len(), 2);
        assert!(st.project.object(st.obj).unwrap().parent.is_none(), "its parent stayed behind");
        assert!(st.project.drawing(1, 0).is_some());
        // With no layer left at all.
        while !st.project.columns.is_empty() { st.project.remove_column(0) }
        st.col = 0;
        paste(&mut st);
        assert_eq!(st.project.columns.len(), 1);
    }
}

//! Skeletons, inverse kinematics, hooks, tracking and type outlines.
use crate::model::*;

/// Joint of an object: its centre, in stage space.
pub fn joint(p: &Project, id: u32, f: f32) -> (f32, f32) {
    let Some(o) = p.object(id) else { return (0.0, 0.0) };
    p.world(id, f).apply(o.channels[CENTER_X].eval(f), o.channels[CENTER_Y].eval(f))
}
/// Parent→child pairs that form the skeleton (cameras are not bones).
pub fn bones(p: &Project) -> Vec<(u32, u32)> {
    p.objects.iter().filter(|o| !matches!(o.kind, ObjKind::Camera | ObjKind::Group))
        .filter_map(|o| Some((o.parent.filter(|q| p.object(*q).is_some_and(|q| !matches!(q.kind, ObjKind::Camera | ObjKind::Group)))?, o.id))).collect()
}
/// Objects from `id` up to the root, stopping at (and including) the first pinned one.
pub fn chain(p: &Project, id: u32) -> Vec<u32> {
    let mut v = vec![];
    let mut cur = Some(id);
    while let Some(i) = cur {
        let Some(o) = p.object(i).filter(|o| !matches!(o.kind, ObjKind::Camera | ObjKind::Group)) else { break };
        v.push(i);
        if o.pinned { break }
        cur = o.parent;
    }
    v
}
/// Move the centre of an object without moving its artwork.
pub fn set_joint(p: &mut Project, id: u32, f: f32, to: (f32, f32), key: bool) {
    let before = p.world(id, f);
    let (x, y) = before.inverse().apply(to.0, to.1);
    if let Some(o) = p.object_mut(id) {
        for (c, v) in [(CENTER_X, x), (CENTER_Y, y)] { let d = v - o.channels[c].base(f); o.channels[c].nudge(f, d, key) }
    }
    // Position compensates for the new pivot: compare where the pivot lands now and before.
    let after = p.world(id, f);
    let (a, b) = (before.apply(x, y), after.apply(x, y));
    let parent = p.above(id, f).inverse();
    let (u, v) = (parent.apply(a.0, a.1), parent.apply(b.0, b.1));
    if let Some(o) = p.object_mut(id) {
        for (c, d) in [(POS_X, u.0 - v.0), (POS_Y, u.1 - v.1)] {
            o.channels[c].nudge(f, d, key);
        }
    }
}
/// Parent keeping the child where it is at frame `f`.
pub fn parent_keep(p: &mut Project, child: u32, parent: Option<u32>, f: f32, key: bool) -> bool {
    if parent.is_some_and(|q| !p.can_parent(child, q)) { return false }
    let at = joint(p, child, f);
    if let Some(o) = p.object_mut(child) { o.parent = parent; o.parent_hook = None }
    let inv = p.above(child, f).inverse();
    let now = joint(p, child, f);
    let (a, b) = (inv.apply(at.0, at.1), inv.apply(now.0, now.1));
    if let Some(o) = p.object_mut(child) {
        for (c, d) in [(POS_X, a.0 - b.0), (POS_Y, a.1 - b.1)] {
            o.channels[c].nudge(f, d, key);
        }
    }
    true
}

/// Cyclic coordinate descent: rotate each joint of the chain so the grabbed point, fixed in the
/// space of `id`, reaches `target`. The pinned (or root) joint only rotates.
pub fn ik(p: &mut Project, id: u32, grabbed: (f32, f32), target: (f32, f32), f: f32, key: bool) {
    let list = chain(p, id);
    for _ in 0..12 {
        for j in &list {
            let e = p.world(id, f).apply(grabbed.0, grabbed.1);
            let c = joint(p, *j, f);
            if (e.0 - target.0).hypot(e.1 - target.1) < 0.05 { return }
            let (a, b) = ((e.1 - c.1).atan2(e.0 - c.0), (target.1 - c.1).atan2(target.0 - c.0));
            if (e.0 - c.0).hypot(e.1 - c.1) < 1e-3 || (target.0 - c.0).hypot(target.1 - c.1) < 1e-3 { continue }
            let mut d = (b - a).to_degrees();
            if d > 180.0 { d -= 360.0 }
            if d < -180.0 { d += 360.0 }
            // A mirrored parent reverses the direction of rotation.
            let up = p.above(*j, f).0;
            if up[0] * up[3] - up[1] * up[2] < 0.0 { d = -d }
            if let Some(o) = p.object_mut(*j) {
                let v = o.channels[ROT].base(f) + d;
                o.channels[ROT].put(f, v, key);
            }
        }
    }
}

/// Bone nearest to a point, with its distance.
pub fn pick(p: &Project, x: f32, y: f32, f: f32) -> Option<(u32, f32)> {
    p.objects.iter().filter(|o| !matches!(o.kind, ObjKind::Camera | ObjKind::Group))
        .map(|o| { let j = joint(p, o.id, f); (o.id, (j.0 - x).hypot(j.1 - y)) })
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

// ---------------------------------------------------------------- tracker

/// Find where the `size` square around (x, y) of `a` went in `b`, searching `reach` pixels around.
pub fn track(a: &[u8], b: &[u8], w: u32, h: u32, x: f32, y: f32, size: i32, reach: i32) -> Option<(f32, f32)> {
    let (w, h, x, y) = (w as i32, h as i32, x.round() as i32, y.round() as i32);
    let get = |d: &[u8], x: i32, y: i32| -> [i32; 4] {
        if x < 0 || y < 0 || x >= w || y >= h { return [0; 4] }
        let i = ((y * w + x) * 4) as usize;
        [d[i] as i32, d[i + 1] as i32, d[i + 2] as i32, d[i + 3] as i32]
    };
    let r = size / 2;
    let flat = get(a, x - r, y - r);
    // A uniform patch matches everywhere: refuse rather than drift.
    if (-r..=r).all(|dy| (-r..=r).all(|dx| get(a, x + dx, y + dy) == flat)) { return None }
    let score = |ox: i32, oy: i32, limit: i64| -> i64 {
        let mut s = 0i64;
        for dy in -r..=r {
            for dx in -r..=r {
                let (p, q) = (get(a, x + dx, y + dy), get(b, x + dx + ox, y + dy + oy));
                for k in 0..4 { s += ((p[k] - q[k]) * (p[k] - q[k])) as i64 }
            }
            if s > limit { return s }
        }
        s
    };
    let mut best = (score(0, 0, i64::MAX), 0, 0);
    for oy in -reach..=reach {
        for ox in -reach..=reach {
            let s = score(ox, oy, best.0);
            if s < best.0 || (s == best.0 && ox * ox + oy * oy < best.1 * best.1 + best.2 * best.2) { best = (s, ox, oy) }
        }
    }
    let worst = 255i64 * 255 * 4 * ((2 * r + 1) * (2 * r + 1)) as i64;
    (best.0 * 5 < worst).then_some(((x + best.1) as f32, (y + best.2) as f32))
}

// ---------------------------------------------------------------- type

pub const FONTS: [(&str, &str); 8] = [
    ("Inter", ""), ("Arial", "arial.ttf"), ("Arial Bold", "arialbd.ttf"), ("Times New Roman", "times.ttf"), ("Georgia", "georgia.ttf"),
    ("Verdana", "verdana.ttf"), ("Courier New", "cour.ttf"), ("Comic Sans MS", "comic.ttf"),
];
/// Where the file of a font may be. Linux often has the Liberation fonts, of the same widths, in
/// place of Arial, Times New Roman and Courier New.
fn font_files(name: &str, file: &str) -> Vec<String> {
    if cfg!(windows) { return vec![format!("C:/Windows/Fonts/{file}")] }
    if cfg!(target_os = "macos") { return ["/System/Library/Fonts/Supplemental", "/Library/Fonts"].iter().map(|d| format!("{d}/{name}.ttf")).collect() }
    let mut v = vec![format!("/usr/share/fonts/truetype/msttcorefonts/{file}")];
    let like = match name { "Arial" => "Sans-Regular", "Arial Bold" => "Sans-Bold", "Times New Roman" => "Serif-Regular", "Courier New" => "Mono-Regular", _ => return v };
    v.extend(["truetype/liberation", "truetype/liberation2", "liberation", "liberation-fonts", "TTF"].iter().map(|d| format!("/usr/share/fonts/{d}/Liberation{like}.ttf")));
    v
}
/// Each font is read once; the Type tool lays text out at every frame while typing.
fn font_data(i: usize) -> std::sync::Arc<Vec<u8>> {
    use std::sync::{Arc, Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<Vec<Option<Arc<Vec<u8>>>>>> = OnceLock::new();
    let mut c = CACHE.get_or_init(|| Mutex::new(vec![None; FONTS.len() + 1])).lock().unwrap_or_else(|e| e.into_inner());
    let slot = i.min(FONTS.len());
    c[slot].get_or_insert_with(|| {
        let f = FONTS.get(i).map_or("", |f| f.1);
        let disk = (!f.is_empty()).then(|| font_files(FONTS[i].0, f).iter().find_map(|p| std::fs::read(p).ok())).flatten();
        Arc::new(disk.unwrap_or_else(|| include_bytes!("../assets/fonts/Inter.ttf").to_vec()))
    }).clone()
}
struct Outline { m: [f32; 3], cur: Vec<(f32, f32)>, done: Vec<Vec<(f32, f32)>> }
impl Outline {
    fn p(&self, x: f32, y: f32) -> (f32, f32) { (self.m[0] + x * self.m[2], self.m[1] - y * self.m[2]) }
}
impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) { self.close(); let p = self.p(x, y); self.cur.push(p) }
    fn line_to(&mut self, x: f32, y: f32) { let p = self.p(x, y); self.cur.push(p) }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, b, c) = (self.cur.last().copied().unwrap_or_default(), self.p(x1, y1), self.p(x, y));
        for i in 1..=8 { let t = i as f32 / 8.0; let q = 1.0 - t; self.cur.push((q * q * a.0 + 2.0 * q * t * b.0 + t * t * c.0, q * q * a.1 + 2.0 * q * t * b.1 + t * t * c.1)) }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, c, d) = (self.cur.last().copied().unwrap_or_default(), self.p(x1, y1), self.p(x2, y2), self.p(x, y));
        for i in 1..=10 {
            let t = i as f32 / 10.0;
            let q = 1.0 - t;
            let f = |a: f32, b: f32, c: f32, d: f32| q * q * q * a + 3.0 * q * q * t * b + 3.0 * q * t * t * c + t * t * t * d;
            self.cur.push((f(a.0, b.0, c.0, d.0), f(a.1, b.1, c.1, d.1)));
        }
    }
    fn close(&mut self) { if self.cur.len() > 2 { self.done.push(std::mem::take(&mut self.cur)) } else { self.cur.clear() } }
}
/// Glyph outlines as filled strokes, one per glyph; inner contours become holes.
pub fn text(t: &str, font: usize, size: f32, x: f32, y: f32, style: usize, vertical: bool) -> Vec<VStroke> {
    let data = font_data(font);
    let Ok(face) = ttf_parser::Face::parse(&data, 0) else { return vec![] };
    let k = size / face.units_per_em() as f32;
    let line = (face.ascender() as f32 - face.descender() as f32 + face.line_gap() as f32) * k;
    let (mut cx, mut cy) = (x, y);
    let mut out = vec![];
    for ch in t.chars() {
        if ch == '\n' { if vertical { cx -= line; cy = y } else { cx = x; cy += line } continue }
        let Some(g) = face.glyph_index(ch) else { continue };
        let mut o = Outline { m: [cx, cy, k], cur: vec![], done: vec![] };
        face.outline_glyph(g, &mut o);
        ttf_parser::OutlineBuilder::close(&mut o);
        let mut polys: Vec<Vec<[f32; 3]>> = o.done.into_iter().map(|c| c.into_iter().map(|p| [p.0, p.1, 0.0]).collect()).collect();
        if !polys.is_empty() {
            // Overlapping contours of one glyph share a winding fill, so one stroke per glyph is enough.
            let first = polys.remove(0);
            out.push(VStroke { fill: true, holes: polys, winding: true, ..VStroke::line(first, style) });
        }
        let adv = face.glyph_hor_advance(g).unwrap_or(face.units_per_em()) as f32 * k;
        if vertical { cy += line } else { cx += adv }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Three pegs in a row, 100 apart, each parented to the previous one.
    fn arm() -> (Project, [u32; 3]) {
        let mut p = Project::new();
        let ids = [0, 1, 2].map(|i| p.add_object(format!("b{i}"), ObjKind::Peg));
        for i in 0..3 {
            p.object_mut(ids[i]).unwrap().channels[POS_X].default = i as f32 * 100.0;
            if i > 0 { assert!(parent_keep(&mut p, ids[i], Some(ids[i - 1]), 0.0, true)) }
        }
        (p, ids)
    }
    #[test]
    fn parenting_keeps_position_and_builds_bones() {
        let (p, ids) = arm();
        assert!((joint(&p, ids[2], 0.0).0 - 200.0).abs() < 1e-3);
        assert_eq!(bones(&p), vec![(ids[0], ids[1]), (ids[1], ids[2])]);
        let mut q = p.clone();
        assert!(!parent_keep(&mut q, ids[0], Some(ids[2]), 0.0, true));
    }
    #[test]
    fn ik_reaches_and_keeps_bone_lengths() {
        let (mut p, ids) = arm();
        ik(&mut p, ids[2], (0.0, 0.0), (60.0, 120.0), 0.0, true);
        let j = ids.map(|i| joint(&p, i, 0.0));
        assert!((j[2].0 - 60.0).hypot(j[2].1 - 120.0) < 1.0, "{j:?}");
        for w in j.windows(2) { assert!(((w[0].0 - w[1].0).hypot(w[0].1 - w[1].1) - 100.0).abs() < 0.1) }
        assert_eq!(j[0], (0.0, 0.0));
        assert!(p.object(ids[0]).unwrap().channels[ROT].keys.len() == 1);
    }
    #[test]
    fn pin_stops_the_chain() {
        let (mut p, ids) = arm();
        p.object_mut(ids[1]).unwrap().pinned = true;
        ik(&mut p, ids[2], (0.0, 0.0), (100.0, 100.0), 0.0, false);
        assert_eq!(p.object(ids[0]).unwrap().channels[ROT].default, 0.0);
        let j = joint(&p, ids[1], 0.0);
        assert!((j.0 - 100.0).abs() < 1e-3 && j.1.abs() < 1e-3);
    }
    #[test]
    fn moving_a_joint_leaves_artwork_in_place() {
        let (mut p, ids) = arm();
        p.object_mut(ids[1]).unwrap().channels[ROT].default = 35.0;
        let before = p.world(ids[1], 0.0).apply(10.0, 20.0);
        set_joint(&mut p, ids[1], 0.0, (130.0, 40.0), true);
        let after = p.world(ids[1], 0.0).apply(10.0, 20.0);
        assert!((before.0 - after.0).abs() < 0.01 && (before.1 - after.1).abs() < 0.01);
        let j = joint(&p, ids[1], 0.0);
        assert!((j.0 - 130.0).abs() < 0.01 && (j.1 - 40.0).abs() < 0.01);
    }
    #[test]
    fn hooks_drag_children() {
        let mut p = Project::new();
        p.width = 4;
        p.height = 4;
        p.new_drawing(0, 0);
        p.new_drawing(0, 1);
        let (col, lvl) = (p.columns[0].obj, p.columns[0].level);
        let l = p.levels.get_mut(&lvl).unwrap();
        l.hooks.entry(1).or_default().insert(1, [0.0, 0.0]);
        l.hooks.entry(1).or_default().insert(2, [30.0, 5.0]);
        let peg = p.add_object("hat".into(), ObjKind::Peg);
        let o = p.object_mut(peg).unwrap();
        o.parent = Some(col);
        o.parent_hook = Some(1);
        assert_eq!(joint(&p, peg, 0.0), (0.0, 0.0));
        assert_eq!(joint(&p, peg, 1.0), (30.0, 5.0));
    }
    #[test]
    fn tracker_follows_a_dot() {
        let img = |cx: i32, cy: i32| -> Vec<u8> { (0..64 * 64).flat_map(|i| { let v = if ((i % 64 - cx).pow(2) + (i / 64 - cy).pow(2)) < 16 { 255 } else { 0 }; [v, v, v, 255] }).collect() };
        assert_eq!(track(&img(20, 20), &img(27, 23), 64, 64, 20.0, 20.0, 13, 12), Some((27.0, 23.0)));
        assert_eq!(track(&vec![0; 64 * 64 * 4], &img(27, 23), 64, 64, 20.0, 20.0, 13, 12), None);
    }
    #[test]
    fn text_has_counters() {
        let s = text("Ao", 0, 100.0, 0.0, 0.0, 1, false);
        assert_eq!(s.len(), 2);
        assert!(s.iter().all(|s| s.fill && !s.holes.is_empty()));
        assert!(s[1].pts[0][0] > s[0].pts[0][0]);
    }
}

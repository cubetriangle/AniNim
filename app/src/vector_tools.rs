//! Vector editing operations. Deformation laws follow tnztools / tstrokedeformations: a Gaussian
//! exp(-x²) whose argument spans ±3 over the tool range, measured along the stroke.
use crate::model::{BezNode, VStroke, Vector};

pub type P = [f32; 3];
pub fn dist(a: P, b: P) -> f32 { (a[0] - b[0]).hypot(a[1] - b[1]) }
fn mix(a: P, b: P, t: f32) -> P { std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t) }
/// Falloff at distance `d` for a tool range `r`.
pub fn potential(d: f32, r: f32) -> f32 { let x = d / r.max(1e-3) * 3.0; if x.abs() > 3.0 { 0.0 } else { (-x * x).exp() } }

/// Arc length at every point.
pub fn lengths(p: &[P]) -> Vec<f32> {
    let mut v = vec![0.0; p.len()];
    for i in 1..p.len() { v[i] = v[i - 1] + dist(p[i - 1], p[i]) }
    v
}
/// Make segments at most `step` long so deformations have points to act on.
pub fn densify(p: &[P], step: f32) -> Vec<P> {
    let mut out = vec![];
    for w in p.windows(2) {
        let n = (dist(w[0], w[1]) / step.max(0.1)).ceil().max(1.0) as usize;
        out.extend((0..n).map(|i| mix(w[0], w[1], i as f32 / n as f32)));
    }
    out.extend(p.last());
    out
}
/// Ramer-Douglas-Peucker, thickness included.
/// A smooth curve through every point (centripetal Catmull-Rom: no loops or overshoot where
/// points bunch up), at most `step` apart and at most 48 pieces per span. Quick strokes, whose
/// samples arrive far apart, come out as curves rather than straight pieces. Width follows along.
pub fn smooth_path(p: &[P], step: f32) -> Vec<P> {
    if p.len() < 3 { return p.to_vec() }
    let step = step.max(0.5);
    let lerp = |a: P, b: P, t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
    let mirror = |a: P, b: P| [2.0 * a[0] - b[0], 2.0 * a[1] - b[1], a[2]];
    let mut out = vec![p[0]];
    for i in 0..p.len() - 1 {
        let (p1, p2) = (p[i], p[i + 1]);
        let p0 = if i > 0 { p[i - 1] } else { mirror(p1, p2) };
        let p3 = if i + 2 < p.len() { p[i + 2] } else { mirror(p2, p1) };
        let knot = |a: P, b: P| dist(a, b).sqrt().max(1e-3);
        let (t1, t2, t3) = { let t1 = knot(p0, p1); let t2 = t1 + knot(p1, p2); (t1, t2, t2 + knot(p2, p3)) };
        let n = (dist(p1, p2) / step).ceil().clamp(1.0, 48.0) as usize;
        for k in 1..=n {
            let t = t1 + (t2 - t1) * k as f32 / n as f32;
            let a1 = lerp(p0, p1, t / t1);
            let a2 = lerp(p1, p2, (t - t1) / (t2 - t1));
            let a3 = lerp(p2, p3, (t - t2) / (t3 - t2));
            let b1 = lerp(a1, a2, t / t2);
            let b2 = lerp(a2, a3, (t - t1) / (t3 - t1));
            let mut c = lerp(b1, b2, (t - t1) / (t2 - t1));
            // Width straight between the samples: a curve may not invent thickness.
            c[2] = p1[2] + (p2[2] - p1[2]) * k as f32 / n as f32;
            out.push(if k == n { p2 } else { c });
        }
    }
    out
}
pub fn simplify(p: &[P], eps: f32) -> Vec<P> {
    if p.len() < 3 { return p.to_vec() }
    let mut keep = vec![false; p.len()];
    keep[0] = true;
    keep[p.len() - 1] = true;
    let mut todo = vec![(0, p.len() - 1)];
    while let Some((a, b)) = todo.pop() {
        let (mut best, mut at) = (eps, 0);
        for i in a + 1..b {
            let (t, d) = project(p[a], p[b], p[i][0], p[i][1]);
            let d = d.max((p[i][2] - (p[a][2] + (p[b][2] - p[a][2]) * t)).abs() * 0.5);
            if d > best { best = d; at = i }
        }
        if at > 0 { keep[at] = true; todo.push((a, at)); todo.push((at, b)) }
    }
    p.iter().zip(keep).filter(|x| x.1).map(|x| *x.0).collect()
}
/// Parameter and distance of the closest point of segment ab.
pub fn project(a: P, b: P, x: f32, y: f32) -> (f32, f32) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l = dx * dx + dy * dy;
    let t = if l > 0.0 { (((x - a[0]) * dx + (y - a[1]) * dy) / l).clamp(0.0, 1.0) } else { 0.0 };
    (t, (x - a[0] - dx * t).hypot(y - a[1] - dy * t))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit { pub stroke: usize, pub seg: usize, pub t: f32, pub d: f32 }
/// Closest stroke to a point.
pub fn nearest(v: &Vector, x: f32, y: f32) -> Option<Hit> {
    let mut best: Option<Hit> = None;
    for (k, s) in v.strokes.iter().enumerate().filter(|s| !s.1.fill) {
        for (i, w) in s.pts.windows(2).enumerate() {
            let (t, d) = project(w[0], w[1], x, y);
            if best.is_none_or(|b| d < b.d) { best = Some(Hit { stroke: k, seg: i, t, d }) }
        }
    }
    best
}
pub fn arc(p: &[P], h: Hit) -> f32 { lengths(p)[h.seg] + dist(p[h.seg], p[h.seg + 1]) * h.t }
fn closed(p: &[P]) -> bool { p.len() > 3 && dist(p[0], p[p.len() - 1]) < 0.5 }

/// Magnet: drag every stroke point around the cursor.
pub fn magnet(v: &mut Vector, c: (f32, f32), d: (f32, f32), size: f32) {
    let r = size * 0.7;
    for s in &mut v.strokes {
        if !s.pts.iter().any(|p| (p[0] - c.0).hypot(p[1] - c.1) < r * 1.5) && !s.pts.windows(2).any(|w| project(w[0], w[1], c.0, c.1).1 < r) { continue }
        s.pts = densify(&s.pts, (r / 6.0).max(1.0));
        s.nodes.clear();
        for p in &mut s.pts {
            let k = potential((p[0] - c.0).hypot(p[1] - c.1), r);
            p[0] += d.0 * k;
            p[1] += d.1 * k;
        }
    }
}

/// Pinch: pull a stroke by one point; sharp corners stop the deformation.
pub fn pinch(p: &[P], s0: f32, d: (f32, f32), range: f32, corner: f32) -> Vec<P> {
    let mut p = densify(p, (range / 24.0).clamp(1.0, 8.0));
    let l = lengths(&p);
    let total = *l.last().unwrap_or(&0.0);
    let (mut lo, mut hi) = (s0 - range, s0 + range);
    for i in 1..p.len().saturating_sub(1) {
        if turn(p[i - 1], p[i], p[i + 1]) > corner {
            if l[i] < s0 - 1.0 { lo = lo.max(l[i]) } else if l[i] > s0 + 1.0 { hi = hi.min(l[i]) }
        }
    }
    let loops = closed(&p);
    for i in 0..p.len() {
        let mut x = l[i] - s0;
        if loops { if x > total / 2.0 { x -= total } if x < -total / 2.0 { x += total } }
        else if l[i] < lo || l[i] > hi { continue }
        let side = if x < 0.0 { s0 - lo } else { hi - s0 };
        let k = potential(x, side.min(range));
        p[i][0] += d.0 * k;
        p[i][1] += d.1 * k;
    }
    p
}
/// Turning angle in degrees.
fn turn(a: P, b: P, c: P) -> f32 {
    let (u, v) = ((b[0] - a[0], b[1] - a[1]), (c[0] - b[0], c[1] - b[1]));
    (u.0 * v.1 - u.1 * v.0).atan2(u.0 * v.0 + u.1 * v.1).abs().to_degrees()
}

/// Pump: grow or shrink thickness around a point of the stroke.
pub fn pump(p: &[P], s0: f32, delta: f32, size: f32) -> Vec<P> {
    let mut p = densify(p, (size / 8.0).clamp(1.0, 8.0));
    let l = lengths(&p);
    for i in 0..p.len() { p[i][2] = (p[i][2] + delta * potential(l[i] - s0, size)).max(0.0) }
    p
}

/// Iron: smooth the part of a stroke under the cursor.
pub fn iron(p: &mut [P], c: (f32, f32), r: f32) {
    let old = p.to_vec();
    for i in 1..p.len().saturating_sub(1) {
        let d = (old[i][0] - c.0).hypot(old[i][1] - c.1);
        let k = potential(d, r) * 0.8;
        for a in 0..3 { p[i][a] += ((old[i - 1][a] + old[i + 1][a]) / 2.0 - old[i][a]) * k }
    }
}

/// Bender: strokes crossing the segment a-b are bent by `angle`, on the side `towards`.
pub fn bend(v: &Vector, a: (f32, f32), b: (f32, f32), angle: f32, towards: f32) -> Vec<VStroke> {
    v.strokes.iter().map(|s| {
        let Some((i, t)) = s.pts.windows(2).enumerate().find_map(|(i, w)| cross(w[0], w[1], [a.0, a.1, 0.0], [b.0, b.1, 0.0]).map(|t| (i, t.0))) else { return s.clone() };
        let pivot = mix(s.pts[i], s.pts[i + 1], t);
        let mut out = s.clone();
        out.nodes.clear();
        let mut pts = s.pts[..=i].to_vec();
        pts.push(pivot);
        let k = pts.len() - 1;
        pts.extend(&s.pts[i + 1..]);
        let side = |p: P| ((b.0 - a.0) * (p[1] - a.1) - (b.1 - a.1) * (p[0] - a.0)) * towards > 0.0;
        // Which end of the stroke lies on the dragged side?
        let forward = side(pts[(k + 1).min(pts.len() - 1)]);
        let half: Vec<P> = if forward { pts[k..].to_vec() } else { pts[..=k].iter().rev().copied().collect() };
        let half = densify(&half, 4.0);
        let l = lengths(&half);
        let len = l.last().copied().unwrap_or(1.0).max(1.0);
        let bent: Vec<P> = half.iter().zip(&l).map(|(p, d)| {
            let ang = angle * (1.0 - potential(*d, len));
            let (sn, cs) = ang.sin_cos();
            let (x, y) = (p[0] - pivot[0], p[1] - pivot[1]);
            [pivot[0] + x * cs - y * sn, pivot[1] + x * sn + y * cs, p[2]]
        }).collect();
        out.pts = if forward { pts[..k].iter().copied().chain(bent).collect() }
            else { bent.into_iter().rev().chain(pts[k + 1..].iter().copied()).collect() };
        out
    }).collect()
}

/// Intersection parameters of two segments.
pub fn cross(a: P, b: P, c: P, d: P) -> Option<(f32, f32)> {
    let (r, s) = ((b[0] - a[0], b[1] - a[1]), (d[0] - c[0], d[1] - c[1]));
    let k = r.0 * s.1 - r.1 * s.0;
    if k.abs() < 1e-6 { return None }
    let (t, u) = (((c[0] - a[0]) * s.1 - (c[1] - a[1]) * s.0) / k, ((c[0] - a[0]) * r.1 - (c[1] - a[1]) * r.0) / k);
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then_some((t, u))
}

/// Cutter: split a stroke (a closed one is only opened).
pub fn cut(v: &mut Vector, h: Hit, snap: bool) {
    let s = v.strokes[h.stroke].clone();
    let (mut seg, mut t) = (h.seg, h.t);
    if snap {
        let here = arc(&s.pts, h);
        let l = lengths(&s.pts);
        let mut best = f32::MAX;
        for (k, o) in v.strokes.iter().enumerate().filter(|o| !o.1.fill) {
            for (i, w) in s.pts.windows(2).enumerate() {
                for (j, q) in o.pts.windows(2).enumerate() {
                    if k == h.stroke && i.abs_diff(j) < 2 { continue }
                    if let Some((a, _)) = cross(w[0], w[1], q[0], q[1]) {
                        let d = (l[i] + (l[i + 1] - l[i]) * a - here).abs();
                        if d < best { best = d; seg = i; t = a }
                    }
                }
            }
        }
    }
    let m = mix(s.pts[seg], s.pts[seg + 1], t);
    let mut a = s.pts[..=seg].to_vec();
    a.push(m);
    let mut b = vec![m];
    b.extend(&s.pts[seg + 1..]);
    if closed(&s.pts) {
        b.extend(&a[1..]);
        v.strokes[h.stroke] = VStroke { pts: b, nodes: vec![], ..s };
        return;
    }
    let long = |p: &Vec<P>| lengths(p).last().copied().unwrap_or(0.0) > 0.1;
    let parts: Vec<VStroke> = [a, b].into_iter().filter(long).map(|pts| VStroke { pts, nodes: vec![], ..s.clone() }).collect();
    v.strokes.splice(h.stroke..=h.stroke, parts);
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TapeMode { EndToEnd, EndToLine, LineToLine }
/// Something the tape can attach to: a stroke and a point of it.
pub fn tape_target(v: &Vector, x: f32, y: f32, tol: f32, want_end: bool) -> Option<(usize, P, Option<bool>)> {
    let mut best = (tol, None);
    for (k, s) in v.strokes.iter().enumerate().filter(|s| !s.1.fill && !closed(&s.1.pts)) {
        for last in [false, true] {
            let p = if last { s.pts[s.pts.len() - 1] } else { s.pts[0] };
            let d = (p[0] - x).hypot(p[1] - y);
            if d < best.0 { best = (d, Some((k, p, Some(last)))) }
        }
    }
    if best.1.is_some() || want_end { return best.1 }
    let h = nearest(v, x, y).filter(|h| h.d < tol)?;
    let p = &v.strokes[h.stroke].pts;
    Some((h.stroke, mix(p[h.seg], p[h.seg + 1], h.t), None))
}
/// Close the gap between two targets: merge the strokes or add a bridging one.
pub fn tape(v: &mut Vector, a: (usize, P, Option<bool>), b: (usize, P, Option<bool>), join: bool, smooth: bool) {
    if let (true, Some(ea), Some(eb)) = (join, a.2, b.2) {
        if a.0 == b.0 {
            if ea != eb { let s = &mut v.strokes[a.0]; let f = s.pts[0]; s.pts.push(f); s.nodes.clear() }
            return;
        }
        let mut p = v.strokes[a.0].pts.clone();
        let mut q = v.strokes[b.0].pts.clone();
        if !ea { p.reverse() }
        if eb { q.reverse() }
        let n = p.len();
        p.extend(q);
        if smooth {
            p = densify(&p, 4.0);
            let k = n.min(p.len() - 1);
            let c = (p[k][0], p[k][1]);
            for _ in 0..12 { iron(&mut p, c, 24.0) }
        }
        let style = v.strokes[a.0].style;
        v.strokes[a.0] = VStroke { pts: p, style, ..VStroke::line(vec![], style) };
        v.strokes.remove(b.0);
        return;
    }
    let style = v.strokes[a.0].style;
    v.strokes.push(VStroke::line(vec![a.1, b.1], style));
}
/// Auto-close every endpoint gap smaller than `d` inside a region.
pub fn auto_close(v: &mut Vector, d: f32, inside: impl Fn(f32, f32) -> bool) -> usize {
    let mut ends: Vec<(usize, P, Option<bool>)> = vec![];
    for (k, s) in v.strokes.iter().enumerate().filter(|s| !s.1.fill && !closed(&s.1.pts) && s.1.pts.len() > 1) {
        for e in [false, true] {
            let p = if e { s.pts[s.pts.len() - 1] } else { s.pts[0] };
            if inside(p[0], p[1]) { ends.push((k, p, Some(e))) }
        }
    }
    let mut pairs = vec![];
    for i in 0..ends.len() {
        for j in i + 1..ends.len() {
            let x = dist(ends[i].1, ends[j].1);
            let len = lengths(&v.strokes[ends[i].0].pts).last().copied().unwrap_or(0.0);
            if x <= d && x > 0.01 && (ends[i].0 != ends[j].0 || len > x * 2.0) { pairs.push((x, i, j)) }
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut used = vec![false; ends.len()];
    let mut add = vec![];
    for (_, i, j) in pairs {
        if used[i] || used[j] { continue }
        (used[i], used[j]) = (true, true);
        add.push(VStroke::line(vec![ends[i].1, ends[j].1], v.strokes[ends[i].0].style));
    }
    // Remaining free ends reach for the nearest line.
    for (e, u) in ends.iter().zip(&used) {
        if *u { continue }
        let mut best = (d, None);
        for (k, s) in v.strokes.iter().enumerate().filter(|s| !s.1.fill) {
            let l = lengths(&s.pts);
            let total = l.last().copied().unwrap_or(0.0);
            for (i, w) in s.pts.windows(2).enumerate() {
                let (t, x) = project(w[0], w[1], e.1[0], e.1[1]);
                let along = l[i] + (l[i + 1] - l[i]) * t;
                let from_end = if e.2 == Some(true) { total - along } else { along };
                if k == e.0 && from_end < d * 2.0 { continue }
                if x < best.0 && x > 0.01 { best = (x, Some(mix(w[0], w[1], t))) }
            }
        }
        if let Some(q) = best.1 { add.push(VStroke::line(vec![e.1, q], v.strokes[e.0].style)) }
    }
    let n = add.len();
    v.strokes.extend(add);
    n
}

// ---------------------------------------------------------------- Bezier control points

/// Fit smooth nodes to a polyline: corners and extremes of the simplified line become nodes,
/// Catmull-Rom tangents become handles.
pub fn to_nodes(p: &[P], eps: f32) -> Vec<BezNode> {
    let k = simplify(p, eps);
    let n = k.len();
    let loops = closed(&k);
    (0..n).map(|i| {
        let prev = if i > 0 { Some(k[i - 1]) } else if loops { Some(k[n - 2]) } else { None };
        let next = if i + 1 < n { Some(k[i + 1]) } else if loops { Some(k[1]) } else { None };
        let mut node = BezNode { p: k[i], l: [0.0; 2], r: [0.0; 2], smooth: false };
        match (prev, next) {
            (Some(a), Some(b)) if turn(a, k[i], b) < 60.0 => {
                let (x, y) = (b[0] - a[0], b[1] - a[1]);
                let len = x.hypot(y).max(1e-3);
                let (da, db) = (dist(a, k[i]) / 3.0, dist(k[i], b) / 3.0);
                node.l = [-x / len * da, -y / len * da];
                node.r = [x / len * db, y / len * db];
                node.smooth = true;
            }
            (a, b) => {
                if let Some(a) = a { node.l = [(a[0] - k[i][0]) / 3.0, (a[1] - k[i][1]) / 3.0] }
                if let Some(b) = b { node.r = [(b[0] - k[i][0]) / 3.0, (b[1] - k[i][1]) / 3.0] }
            }
        }
        node
    }).collect()
}
pub fn from_nodes(n: &[BezNode]) -> Vec<P> {
    let mut out = vec![];
    for w in n.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        let steps = (dist(a.p, b.p) / 4.0).ceil().clamp(4.0, 48.0) as usize;
        for i in 0..steps {
            let t = i as f32 / steps as f32;
            let q = 1.0 - t;
            let f = |k: usize| q * q * q * a.p[k] + 3.0 * q * q * t * (a.p[k] + a.r[k]) + 3.0 * q * t * t * (b.p[k] + b.l[k]) + t * t * t * b.p[k];
            out.push([f(0), f(1), a.p[2] + (b.p[2] - a.p[2]) * t]);
        }
    }
    out.extend(n.last().map(|n| n.p));
    out
}
/// Insert a node on the curve at a hit of the flattened polyline.
pub fn insert_node(s: &mut VStroke, x: f32, y: f32) -> Option<usize> {
    let flat: Vec<Vec<P>> = s.nodes.windows(2).map(from_nodes).collect();
    let (i, p) = flat.iter().enumerate()
        .flat_map(|(i, f)| f.windows(2).map(move |w| { let (t, d) = project(w[0], w[1], x, y); (d, i, mix(w[0], w[1], t)) }).collect::<Vec<_>>())
        .min_by(|a, b| a.0.total_cmp(&b.0)).map(|b| (b.1, b.2))?;
    let (a, b) = (s.nodes[i].p, s.nodes[i + 1].p);
    let (dx, dy) = ((b[0] - a[0]) / 6.0, (b[1] - a[1]) / 6.0);
    for k in 0..2 { s.nodes[i].r[k] *= 0.5; s.nodes[i + 1].l[k] *= 0.5 }
    s.nodes.insert(i + 1, BezNode { p, l: [-dx, -dy], r: [dx, dy], smooth: true });
    s.pts = from_nodes(&s.nodes);
    Some(i + 1)
}

// ---------------------------------------------------------------- geometry helpers

pub fn inside(poly: &[P], x: f32, y: f32) -> bool {
    let n = poly.len();
    (0..n).fold(false, |c, i| {
        let (a, b) = (poly[i], poly[(i + n - 1) % n]);
        if (a[1] > y) != (b[1] > y) && x < (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]) + a[0] { !c } else { c }
    })
}
pub fn hits(s: &VStroke, x: f32, y: f32, tol: f32) -> bool {
    if s.fill { return inside(&s.pts, x, y) && !s.holes.iter().any(|h| inside(h, x, y)) }
    s.pts.windows(2).any(|w| project(w[0], w[1], x, y).1 <= w[0][2].max(w[1][2]) / 2.0 + tol)
        || s.pts.first().is_some_and(|p| (p[0] - x).hypot(p[1] - y) <= p[2] / 2.0 + tol)
}
/// Remove the part of strokes for which `gone` holds, splitting them.
pub fn erase(v: &mut Vector, step: f32, gone: impl Fn(P) -> bool, style: Option<usize>) -> bool {
    let mut changed = false;
    let mut out = vec![];
    for s in v.strokes.drain(..) {
        if style.is_some_and(|x| x != s.style) { out.push(s); continue }
        let d = densify(&s.pts, step.max(0.5));
        if s.fill {
            if d.iter().all(|p| gone(*p)) { changed = true } else { out.push(s) }
            continue;
        }
        if !d.iter().any(|p| gone(*p)) { out.push(s); continue }
        changed = true;
        for run in d.split(|p| gone(*p)).filter(|r| r.len() > 1) {
            out.push(VStroke { pts: simplify(run, 0.15), nodes: vec![], ..s.clone() });
        }
    }
    v.strokes = out;
    changed
}

/// Trace the outline of a mask as polygons: outer contours and holes, boundary kept on the left.
pub fn trace(mask: &[bool], w: usize, h: usize) -> Vec<Vec<(f32, f32)>> {
    use std::collections::HashMap;
    let at = |x: i64, y: i64| x >= 0 && y >= 0 && x < w as i64 && y < h as i64 && mask[y as usize * w + x as usize];
    let mut next: HashMap<(i64, i64), Vec<(i64, i64)>> = HashMap::new();
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            if !at(x, y) { continue }
            if !at(x, y - 1) { next.entry((x, y)).or_default().push((x + 1, y)) }
            if !at(x + 1, y) { next.entry((x + 1, y)).or_default().push((x + 1, y + 1)) }
            if !at(x, y + 1) { next.entry((x + 1, y + 1)).or_default().push((x, y + 1)) }
            if !at(x - 1, y) { next.entry((x, y + 1)).or_default().push((x, y)) }
        }
    }
    let mut out = vec![];
    while let Some(start) = next.keys().next().copied() {
        let mut p = start;
        let mut poly = vec![];
        while let Some(l) = next.get_mut(&p) {
            poly.push((p.0 as f32, p.1 as f32));
            let Some(n) = l.pop() else { break };
            if l.is_empty() { next.remove(&p); }
            p = n;
            if p == start { break }
        }
        if poly.len() > 3 { out.push(poly) }
    }
    out
}
pub fn area(p: &[(f32, f32)]) -> f32 {
    p.iter().zip(p.iter().cycle().skip(1)).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f32>() / 2.0
}

/// Turn a filled mask into a vector fill. `map` converts mask pixels to stage units.
pub fn mask_to_fill(mask: &[bool], w: usize, h: usize, style: usize, map: impl Fn(f32, f32) -> (f32, f32)) -> Option<VStroke> {
    let mut polys: Vec<_> = trace(mask, w, h).into_iter().map(|p| (area(&p), p)).collect();
    polys.sort_by(|a, b| b.0.abs().total_cmp(&a.0.abs()));
    let to = |p: &[(f32, f32)]| -> Vec<P> {
        let mut q: Vec<P> = p.iter().map(|p| { let (x, y) = map(p.0, p.1); [x, y, 0.0] }).collect();
        q.push(q[0]);
        simplify(&q, 0.75)
    };
    let mut it = polys.iter().filter(|p| p.0.abs() > 3.0);
    let first = it.next()?;
    let holes = it.map(|p| to(&p.1)).collect();
    Some(VStroke { fill: true, holes, ..VStroke::line(to(&first.1), style) })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn line() -> Vec<P> { vec![[-100.0, 0.0, 2.0], [100.0, 0.0, 2.0]] }
    fn vec_(l: Vec<Vec<P>>) -> Vector { Vector::of(l.into_iter().map(|p| VStroke::line(p, 0)).collect()) }
    fn y_at(p: &[P], x: f32) -> f32 { p.iter().min_by(|a, b| (a[0] - x).abs().total_cmp(&(b[0] - x).abs())).unwrap()[1] }
    #[test]
    fn pinch_is_local_and_gaussian() {
        let p = pinch(&line(), 100.0, (0.0, 20.0), 50.0, 60.0);
        assert!((y_at(&p, 0.0) - 20.0).abs() < 0.5);
        assert!(y_at(&p, 20.0) > 0.1 && y_at(&p, 20.0) < 20.0);
        assert_eq!(y_at(&p, 80.0), 0.0);
    }
    #[test]
    fn pinch_stops_at_corners() {
        let l = vec![[-100.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 100.0, 1.0]];
        let p = pinch(&l, 90.0, (0.0, -30.0), 80.0, 60.0);
        let far = p.iter().filter(|q| q[1] > 1.0).map(|q| q[0].abs()).fold(0.0, f32::max);
        assert!(far < 1e-3);
        assert_eq!(p.last().unwrap()[1], 100.0);
    }
    #[test]
    fn pump_changes_thickness_only() {
        let p = pump(&line(), 100.0, 6.0, 40.0);
        assert!(p.iter().all(|q| q[1] == 0.0));
        assert!((p.iter().map(|q| q[2]).fold(0.0, f32::max) - 8.0).abs() < 0.2);
        assert_eq!(p[0][2], 2.0);
        assert!(pump(&line(), 100.0, -60.0, 40.0).iter().all(|q| q[2] >= 0.0));
    }
    #[test]
    fn magnet_and_iron() {
        let mut v = vec_(vec![line()]);
        magnet(&mut v, (0.0, 0.0), (0.0, 10.0), 60.0);
        assert!((y_at(&v.strokes[0].pts, 0.0) - 10.0).abs() < 0.6);
        assert_eq!(y_at(&v.strokes[0].pts, 90.0), 0.0);
        let mut p = v.strokes[0].pts.clone();
        for _ in 0..200 { iron(&mut p, (0.0, 5.0), 120.0) }
        assert!(y_at(&p, 0.0) < 6.0);
    }
    #[test]
    fn bender_rotates_one_side() {
        let v = vec_(vec![line()]);
        let o = bend(&v, (0.0, -50.0), (0.0, 50.0), 0.5, -1.0);
        let (a, b) = (o[0].pts[0], *o[0].pts.last().unwrap());
        assert!(dist(a, [-100.0, 0.0, 0.0]) < 1e-3 || dist(b, [100.0, 0.0, 0.0]) < 1e-3);
        assert!(a[1].abs().max(b[1].abs()) > 30.0);
        assert_eq!(bend(&v, (500.0, -50.0), (500.0, 50.0), 0.5, 1.0)[0].pts, line());
    }
    #[test]
    fn cutter_splits_opens_and_snaps() {
        let mut v = vec_(vec![line(), vec![[30.0, -20.0, 1.0], [30.0, 20.0, 1.0]]]);
        let h = nearest(&v, 10.0, 1.0).unwrap();
        cut(&mut v, h, true);
        assert_eq!(v.strokes.len(), 3);
        assert!((v.strokes[0].pts.last().unwrap()[0] - 30.0).abs() < 0.01);
        let mut v = vec_(vec![vec![[0.0, 0.0, 1.0], [50.0, 0.0, 1.0], [50.0, 50.0, 1.0], [0.0, 50.0, 1.0], [0.0, 0.0, 1.0]]]);
        let h = nearest(&v, 25.0, 0.0).unwrap();
        cut(&mut v, h, false);
        assert_eq!(v.strokes.len(), 1);
        assert_eq!(v.strokes[0].pts[0][0], 25.0);
    }
    #[test]
    fn tape_joins_and_auto_closes() {
        let two = || vec_(vec![vec![[0.0, 0.0, 1.0], [40.0, 0.0, 1.0]], vec![[90.0, 0.0, 1.0], [50.0, 0.0, 1.0]]]);
        let mut v = two();
        let a = tape_target(&v, 41.0, 0.0, 5.0, true).unwrap();
        let b = tape_target(&v, 49.0, 0.0, 5.0, true).unwrap();
        tape(&mut v, a, b, true, false);
        assert_eq!(v.strokes.len(), 1);
        assert_eq!((v.strokes[0].pts[0][0], v.strokes[0].pts.last().unwrap()[0]), (0.0, 90.0));
        let mut v = two();
        assert_eq!(auto_close(&mut v, 5.0, |_, _| true), 0);
        assert_eq!(auto_close(&mut v, 12.0, |_, _| true), 1);
        let mut v = vec_(vec![vec![[0.0, 0.0, 1.0], [40.0, 0.0, 1.0]], vec![[46.0, -50.0, 1.0], [46.0, 50.0, 1.0]]]);
        assert_eq!(auto_close(&mut v, 8.0, |_, _| true), 1);
    }
    #[test]
    fn nodes_roundtrip_and_insert() {
        let circle: Vec<P> = (0..=60).map(|i| { let a = i as f32 / 60.0 * std::f32::consts::TAU; [a.cos() * 80.0, a.sin() * 80.0, 4.0] }).collect();
        let n = to_nodes(&circle, 4.0);
        assert!(n.len() < 20);
        for p in from_nodes(&n) { assert!((p[0].hypot(p[1]) - 80.0).abs() < 3.0, "{p:?}") }
        let mut s = VStroke { nodes: n.clone(), ..VStroke::line(circle, 0) };
        assert!(insert_node(&mut s, 56.0, 56.0).is_some());
        assert_eq!(s.nodes.len(), n.len() + 1);
    }
    #[test]
    fn trace_finds_outline_and_hole() {
        let (w, h) = (20, 20);
        let m: Vec<bool> = (0..w * h).map(|i| { let (x, y) = (i % w, i / w); (3..17).contains(&x) && (3..17).contains(&y) && !((8..12).contains(&x) && (8..12).contains(&y)) }).collect();
        let f = mask_to_fill(&m, w, h, 1, |x, y| (x, y)).unwrap();
        assert_eq!(f.holes.len(), 1);
        assert!(hits(&f, 5.0, 5.0, 0.0) && !hits(&f, 10.0, 10.0, 0.0));
    }
}

//! Toonz Raster (colour-mapped) drawings, gap-closing fills, raster tape and floating selections.
use crate::brush_engine::{composite, Blend, Rect};
use crate::model::{new_uid, Mat, Raster};
use crate::sheet::Sheet;
use tiny_skia::Pixmap;

/// Toonz Raster pixel: ink style (12 bits), paint style (12 bits), tone (8 bits).
/// Tone 0 is pure ink and 255 pure paint. Style 0 means transparent; style n is palette entry n-1.
#[derive(Clone)]
pub struct Cm { pub uid: u64, pub w: u32, pub h: u32, pub px: Sheet<u32> }
pub const EMPTY: u32 = 255;
pub fn pack(ink: u32, paint: u32, tone: u32) -> u32 { ink << 20 | paint << 8 | tone }
pub fn unpack(p: u32) -> (u32, u32, u32) { (p >> 20, p >> 8 & 0xfff, p & 0xff) }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Target { Lines, Areas, Both }

/// Ink above this (out of 255) makes a pixel part of a line, and a fill never crosses it: the
/// faintest pencil or charcoal stroke closes an area. Soft edges are then painted behind.
pub const INK: u8 = 8;

impl Cm {
    pub fn new(w: u32, h: u32) -> Self { Cm { uid: new_uid(), w, h, px: Sheet::blank(w, h) } }
    pub fn color(p: u32, palette: &[[u8; 4]]) -> [u8; 4] {
        let (ink, paint, tone) = unpack(p);
        let c = |s: u32| -> [u32; 4] {
            let Some(c) = (s as usize).checked_sub(1).and_then(|s| palette.get(s)) else { return [0; 4] };
            let a = c[3] as u32;
            [c[0] as u32 * a / 255, c[1] as u32 * a / 255, c[2] as u32 * a / 255, a]
        };
        let (i, q) = (c(ink), c(paint));
        std::array::from_fn(|k| ((i[k] * (255 - tone) + q[k] * tone + 127) / 255) as u8)
    }
    /// The whole canvas in the colours of `palette`.
    pub fn bytes(&self, palette: &[[u8; 4]]) -> Vec<u8> {
        let mut v = vec![0; self.px.len() * 4];
        for (i, r) in self.px.rows() { for (o, p) in v[i * 4..].chunks_exact_mut(4).zip(r) { o.copy_from_slice(&Cm::color(*p, palette)) } }
        v
    }
    /// The drawn part in the colours of `palette`, and where it is on the canvas; none when
    /// nothing is drawn.
    pub fn pixmap(&self, palette: &[[u8; 4]]) -> Option<(i32, i32, Pixmap)> {
        // Coloured straight into the pixmap, in parallel: no intermediate buffer.
        use rayon::prelude::*;
        let [x, y, w, h] = self.px.area();
        let mut pm = Pixmap::new(w, h)?;
        pm.data_mut().par_chunks_mut(4 * 4096).zip(self.px.stored().par_chunks(4096))
            .for_each(|(o, p)| for (o, p) in o.chunks_exact_mut(4).zip(p) { o.copy_from_slice(&Cm::color(*p, palette)) });
        Some((x as i32, y as i32, pm))
    }
    pub fn at(&self, x: i32, y: i32) -> Option<u32> {
        (x >= 0 && y >= 0 && x < self.w as i32 && y < self.h as i32).then(|| self.px[(y as u32 * self.w + x as u32) as usize])
    }
    /// Apply `f(pixel, coverage 0..255)` under a disc.
    pub fn disc(&mut self, x: f32, y: f32, r: f32, hard: f32, f: &dyn Fn(u32, u32) -> u32) -> Rect {
        let b = Rect {
            x0: ((x - r - 1.0) as i32).max(0), y0: ((y - r - 1.0) as i32).max(0),
            x1: ((x + r + 2.0) as i32).min(self.w as i32), y1: ((y + r + 2.0) as i32).min(self.h as i32),
        };
        let soft = (r * (1.0 - hard)).max(1.0);
        for py in b.y0..b.y1 {
            for px in b.x0..b.x1 {
                let d = (px as f32 + 0.5 - x).hypot(py as f32 + 0.5 - y);
                let c = ((r + 0.5 - d) / soft).clamp(0.0, 1.0);
                if c <= 0.0 { continue }
                let i = (py as u32 * self.w + px as u32) as usize;
                self.px[i] = f(self.px[i], (c * 255.0) as u32);
            }
        }
        b
    }
    /// Run `disc` along a segment.
    pub fn sweep(&mut self, a: [f32; 3], b: [f32; 3], hard: f32, f: &dyn Fn(u32, u32) -> u32) -> Rect {
        let d = (b[0] - a[0]).hypot(b[1] - a[1]);
        let n = (d / (a[2].min(b[2]) * 0.25).max(0.5)).ceil().max(1.0) as i32;
        let mut r = Rect { x0: i32::MAX, y0: i32::MAX, x1: i32::MIN, y1: i32::MIN };
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let q: [f32; 3] = std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t);
            r = r.union(self.disc(q[0], q[1], (q[2] / 2.0).max(0.4), hard, f));
        }
        r
    }
    /// Areas bounded by ink, optionally closing gaps.
    /// `barrier`: pixels that stop the area besides this drawing's own lines (other layers).
    pub fn region(&self, x: i32, y: i32, gap: u32, barrier: Option<&[bool]>) -> Option<Vec<bool>> {
        let p = self.at(x, y)?;
        let (_, paint, tone) = unpack(p);
        let open = 255 - INK as u32;
        if tone < open { return None }
        use rayon::prelude::*;
        let free: Vec<bool> = self.px.full().par_iter().enumerate().map(|(i, q)| { let (_, b, t) = unpack(*q); t >= open && b == paint && !barrier.is_some_and(|m| m[i]) }).collect();
        if !free[(y as u32 * self.w + x as u32) as usize] { return None }
        Some(region(&free, self.w as usize, self.h as usize, x as usize, y as usize, gap))
    }
    #[cfg(test)]
    pub fn fill(&mut self, x: i32, y: i32, style: u32, gap: u32, target: Target) -> bool { self.fill_over(x, y, style, gap, target, None) }
    /// Fill, with the lines of other layers as extra boundaries.
    pub fn fill_over(&mut self, x: i32, y: i32, style: u32, gap: u32, target: Target, barrier: Option<&[bool]>) -> bool {
        if target != Target::Areas {
            if let Some((ink, _, t)) = self.at(x, y).map(unpack) {
                if t < 200 && ink != 0 { self.fill_line(x, y, style); return true }
            }
        }
        if target == Target::Lines { return false }
        let Some(m) = self.region(x, y, gap, barrier) else { return false };
        self.paint_mask(&m, style, None);
        true
    }
    /// Recolour a connected ink line.
    fn fill_line(&mut self, x: i32, y: i32, style: u32) {
        let Some((ink, ..)) = self.at(x, y).map(unpack) else { return };
        if ink == style { return }
        let mut todo = vec![(x, y)];
        while let Some((x, y)) = todo.pop() {
            let Some((i, p, t)) = self.at(x, y).map(unpack) else { continue };
            if i != ink || t == 255 { continue }
            self.px[(y as u32 * self.w + x as u32) as usize] = pack(style, p, t);
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)] { todo.push((x + dx, y + dy)) }
        }
    }
    /// Paint a region and let it run under the antialiased edge of the lines around it.
    pub fn paint_mask(&mut self, m: &[bool], style: u32, only: Option<u32>) {
        let (w, h) = (self.w as usize, self.h as usize);
        let px = self.px.edit();
        let mut grown = m.to_vec();
        for _ in 0..3 {
            let prev = grown.clone();
            for i in 0..prev.len() {
                if prev[i] || unpack(px[i]).2 == 255 { continue }
                let (x, y) = (i % w, i / w);
                let near = (x > 0 && prev[i - 1]) || (x + 1 < w && prev[i + 1]) || (y > 0 && prev[i - w]) || (y + 1 < h && prev[i + w]);
                if near { grown[i] = true }
            }
        }
        for i in 0..grown.len() {
            if !grown[i] { continue }
            let (ink, p, t) = unpack(px[i]);
            if only.is_none_or(|o| o == p) { px[i] = pack(ink, style, t) }
        }
    }
    pub fn erase_px(p: u32, c: u32, t: Target, only: Option<u32>) -> u32 {
        let (ink, paint, tone) = unpack(p);
        let mut q = (ink, paint, tone);
        if t != Target::Areas && only.is_none_or(|o| o == ink) { q.2 = tone.max(c); if q.2 == 255 { q.0 = 0 } }
        if t != Target::Lines && c > 127 && only.is_none_or(|o| o == paint) { q.1 = 0 }
        pack(q.0, q.1, q.2)
    }
    pub fn ink_px(p: u32, c: u32, style: u32, lock: bool, behind: bool) -> u32 {
        let (ink, paint, tone) = unpack(p);
        if lock && tone == 255 && paint == 0 { return p }
        if behind && tone < 255 { return p }
        let t = 255 - c;
        if t < tone { pack(style, paint, t) } else if t == tone && c > 200 { pack(style, paint, tone) } else { pack(ink, paint, tone) }
    }
}

/// Leak-proof flood: grow the seed only through openings wider than `gap`, then restore the rim.
pub fn region(free: &[bool], w: usize, h: usize, x: usize, y: usize, gap: u32) -> Vec<bool> {
    let seed = y * w + x;
    if !free[seed] { return vec![false; free.len()] }
    let flood = |ok: &dyn Fn(usize) -> bool, start: usize| -> Vec<bool> {
        let mut m = vec![false; free.len()];
        let mut todo = vec![start];
        m[start] = true;
        while let Some(i) = todo.pop() {
            let (x, y) = (i % w, i / w);
            let mut go = |j: usize| if !m[j] && ok(j) { m[j] = true; todo.push(j) };
            if x > 0 { go(i - 1) }
            if x + 1 < w { go(i + 1) }
            if y > 0 { go(i - w) }
            if y + 1 < h { go(i + w) }
        }
        m
    };
    if gap == 0 { return flood(&|i| free[i], seed) }
    // Chamfer distance to the nearest barrier; the image border is not one.
    let mut d: Vec<u32> = free.iter().map(|f| if *f { 1 << 20 } else { 0 }).collect();
    for i in 0..d.len() {
        let (x, y) = (i % w, i / w);
        if x > 0 { d[i] = d[i].min(d[i - 1] + 3) }
        if y > 0 { d[i] = d[i].min(d[i - w] + 3); if x > 0 { d[i] = d[i].min(d[i - w - 1] + 4) } if x + 1 < w { d[i] = d[i].min(d[i - w + 1] + 4) } }
    }
    for i in (0..d.len()).rev() {
        let (x, y) = (i % w, i / w);
        if x + 1 < w { d[i] = d[i].min(d[i + 1] + 3) }
        if y + 1 < h { d[i] = d[i].min(d[i + w] + 3); if x > 0 { d[i] = d[i].min(d[i + w - 1] + 4) } if x + 1 < w { d[i] = d[i].min(d[i + w + 1] + 4) } }
    }
    let need = (gap * 3).div_ceil(2) + 1;
    // Climb from the seed to wide space; a spot narrower than the gap falls back to a plain fill.
    let mut s = seed;
    loop {
        if d[s] >= need { break }
        let (x, y) = (s % w, s / w);
        let mut best = s;
        for (dx, dy) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)] {
            let (a, b) = (x as i32 + dx, y as i32 + dy);
            if a < 0 || b < 0 || a >= w as i32 || b >= h as i32 { continue }
            let j = b as usize * w + a as usize;
            if d[j] > d[best] { best = j }
        }
        if best == s { return flood(&|i| free[i], seed) }
        s = best;
    }
    let mut m = flood(&|i| d[i] >= need, s);
    let mut edge: Vec<usize> = (0..m.len()).filter(|i| m[*i]).collect();
    // Give back exactly the rim the threshold removed. Diagonal steps reach corners; they need a
    // free orthogonal neighbour so they cannot slip through a one-pixel diagonal line.
    for _ in 0..need.div_ceil(3) {
        let mut next = vec![];
        for i in edge {
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)] {
                let (a, b) = (x + dx, y + dy);
                if a < 0 || b < 0 || a >= w as i32 || b >= h as i32 { continue }
                let j = b as usize * w + a as usize;
                let side = dx == 0 || dy == 0 || free[y as usize * w + a as usize] || free[b as usize * w + x as usize];
                if side && !m[j] && free[j] { m[j] = true; next.push(j) }
            }
        }
        edge = next;
    }
    m
}

/// Full-colour flood fill, painted one pixel behind the line art so no fringe shows.
/// Flood fill with the lines of other layers (`barrier`, in this drawing's pixels) as boundaries
/// too: colour painted on its own layer under the ink.
pub fn flood_over(r: &mut Raster, x: i32, y: i32, color: [u8; 4], tol: u8, gap: u32, barrier: Option<&[bool]>) {
    let (w, h) = (r.w as i32, r.h as i32);
    if x < 0 || y < 0 || x >= w || y >= h { return }
    if barrier.is_some_and(|m| m[(y * w + x) as usize]) { return }
    let seed = r.at(x as u32, y as u32);
    let px = r.px.full();
    use rayon::prelude::*;
    // Colours within the tolerance are one area, but any ink is a line: more ink than the seed
    // has (beyond the faintest trace) stops the fill whatever the tolerance.
    let inky = |a: u8| a > seed[3].saturating_add(INK);
    let free: Vec<bool> = px.par_chunks_exact(4).enumerate().map(|(i, p)| p.iter().zip(seed).all(|(a, b)| a.abs_diff(b) <= tol) && !inky(p[3]) && !barrier.is_some_and(|m| m[i])).collect();
    let mut m = region(&free, w as usize, h as usize, x as usize, y as usize, gap);
    // The fill then runs on a few pixels under the soft part of the lines around it (their
    // antialiased edge, the grain of a pencil), so they show colour, never a gap: under this
    // layer's lines where they are not solid, under other layers' lines where this one is clear.
    // Nothing of a line is painted over; it is filled behind.
    let (wu, hu) = (w as usize, h as usize);
    for _ in 0..3 {
        let prev = m.clone();
        for i in 0..m.len() {
            let a = px[i * 4 + 3];
            let under = (inky(a) && a < 250) || barrier.is_some_and(|b| b[i]) && a <= tol;
            if prev[i] || !under { continue }
            let (x, y) = (i % wu, i / wu);
            if (x > 0 && prev[i - 1]) || (x + 1 < wu && prev[i + 1]) || (y > 0 && prev[i - wu]) || (y + 1 < hu && prev[i + wu]) { m[i] = true }
        }
    }
    // Pixels of the area that already hold some ink (the soft edges of lines, within the
    // tolerance) are filled behind, never over: the line keeps its colour and its smooth edge.
    let edge: Vec<bool> = m.par_iter().zip(px.par_chunks_exact(4)).map(|(m, p)| *m && p[3] > seed[3].saturating_add(2)).collect();
    let core: Vec<bool> = m.par_iter().zip(&edge).map(|(a, b)| *a && !*b).collect();
    drop(px);
    paint_mask(r, &core, color, true);
    let c = [color[0] as f32 / 255.0, color[1] as f32 / 255.0, color[2] as f32 / 255.0];
    let px = r.px.edit();
    for i in (0..m.len()).filter(|i| edge[*i]) {
        let o = composite(Blend::Behind, &px[i * 4..i * 4 + 4], c, color[3] as f32 / 255.0);
        px[i * 4..i * 4 + 4].copy_from_slice(&o);
    }
}
pub fn paint_mask(r: &mut Raster, m: &[bool], color: [u8; 4], bleed: bool) {
    let (w, h) = (r.w as i32, r.h as i32);
    let c = [color[0] as f32 / 255.0, color[1] as f32 / 255.0, color[2] as f32 / 255.0];
    let px = r.px.edit();
    for i in 0..m.len() {
        let (x, y) = (i as i32 % w, i as i32 / w);
        let near = || [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dy)| {
            let (a, b) = (x + dx, y + dy);
            a >= 0 && b >= 0 && a < w && b < h && m[(b * w + a) as usize]
        });
        let mode = if m[i] { Blend::Normal } else if bleed && near() { Blend::Behind } else { continue };
        let o = composite(mode, &px[i * 4..i * 4 + 4], c, color[3] as f32 / 255.0);
        px[i * 4..i * 4 + 4].copy_from_slice(&o);
    }
}

/// Coverage mask of a polygon given in pixel coordinates.
pub fn polygon(pts: &[(f32, f32)], w: u32, h: u32) -> Vec<bool> {
    let mut b = tiny_skia::PathBuilder::new();
    for (i, p) in pts.iter().enumerate() { if i == 0 { b.move_to(p.0, p.1) } else { b.line_to(p.0, p.1) } }
    b.close();
    match (b.finish(), tiny_skia::Mask::new(w, h)) {
        (Some(p), Some(mut m)) => {
            m.fill_path(&p, tiny_skia::FillRule::EvenOdd, true, tiny_skia::Transform::identity());
            m.data().iter().map(|v| *v > 127).collect()
        }
        _ => vec![false; (w * h) as usize],
    }
}

// ---------------------------------------------------------------- raster tape

/// Zhang-Suen thinning.
fn skeleton(m: &mut [bool], w: usize, h: usize) {
    let nb = |m: &[bool], i: usize| -> [bool; 8] { [m[i - w], m[i - w + 1], m[i + 1], m[i + w + 1], m[i + w], m[i + w - 1], m[i - 1], m[i - w - 1]] };
    loop {
        let mut changed = false;
        for step in 0..2 {
            let mut del = vec![];
            for y in 1..h.saturating_sub(1) {
                for x in 1..w - 1 {
                    let i = y * w + x;
                    if !m[i] { continue }
                    let n = nb(m, i);
                    let count = n.iter().filter(|b| **b).count();
                    let turns = (0..8).filter(|k| !n[*k] && n[(*k + 1) % 8]).count();
                    let ok = if step == 0 { !(n[0] && n[2] && n[4]) && !(n[2] && n[4] && n[6]) } else { !(n[0] && n[2] && n[6]) && !(n[0] && n[4] && n[6]) };
                    if (2..=6).contains(&count) && turns == 1 && ok { del.push(i) }
                }
            }
            changed |= !del.is_empty();
            for i in del { m[i] = false }
        }
        if !changed { return }
    }
}
/// Segments that close the gaps of a line drawing: free line ends are joined to the nearest line
/// lying ahead of them, within `dist` pixels and `angle` degrees.
pub fn gaps(ink: &[bool], w: usize, h: usize, dist: f32, angle: f32) -> Vec<((f32, f32), (f32, f32))> {
    let mut sk = ink.to_vec();
    skeleton(&mut sk, w, h);
    let near = |i: usize| -> Vec<usize> {
        let (x, y) = ((i % w) as i32, (i / w) as i32);
        (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (x + dx, y + dy))).filter(|p| *p != (x, y) && p.0 >= 0 && p.1 >= 0 && p.0 < w as i32 && p.1 < h as i32)
            .map(|p| p.1 as usize * w + p.0 as usize).filter(|j| sk[*j]).collect()
    };
    let mut out: Vec<((f32, f32), (f32, f32))> = vec![];
    for i in (0..sk.len()).filter(|i| sk[*i]).filter(|i| near(*i).len() == 1) {
        // Walk back along the line to know its direction and which pixels are its own.
        let (mut own, mut cur) = (vec![i], i);
        let reach = (dist * 2.0) as usize + 12;
        for _ in 0..reach { match near(cur).into_iter().find(|j| !own.contains(j)) { Some(j) => { own.push(j); cur = j } None => break } }
        if own.len() < 5 { continue }
        let back = own[own.len().min(12) - 1];
        let p = |i: usize| ((i % w) as f32, (i / w) as f32);
        let (a, b) = (p(i), p(back));
        let dir = (a.1 - b.1).atan2(a.0 - b.0);
        let r = dist.ceil() as i32;
        let mut best = (dist, None);
        for dy in -r..=r {
            for dx in -r..=r {
                let (x, y) = (a.0 as i32 + dx, a.1 as i32 + dy);
                if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 { continue }
                let j = y as usize * w + x as usize;
                let d = (dx as f32).hypot(dy as f32);
                if !sk[j] || d > best.0 || own.contains(&j) { continue }
                let mut t = ((dy as f32).atan2(dx as f32) - dir).abs();
                if t > std::f32::consts::PI { t = std::f32::consts::TAU - t }
                if t.to_degrees() <= angle { best = (d, Some(j)) }
            }
        }
        if let Some(j) = best.1 {
            let q = p(j);
            if !out.iter().any(|o| (o.0 == q && o.1 == a) || (o.0 == a && o.1 == q)) { out.push((a, q)) }
        }
    }
    out
}

// ---------------------------------------------------------------- floating selection

#[derive(Clone)]
pub enum Pixels { Rgba(Pixmap), Cm(Vec<u32>) }
/// Pixels lifted out of a drawing. `m` maps the original pixel space to the transformed one.
#[derive(Clone)]
pub struct Float {
    pub x: i32, pub y: i32, pub w: u32, pub h: u32, pub px: Pixels, pub m: Mat,
    /// The box that was drawn around them, looser than theirs: they are moved from anywhere in it.
    pub zone: [f32; 4],
}

/// The box around what is drawn inside the mask, not around the mask.
fn bounds(mask: &[bool], drawn: impl Fn(usize) -> bool, w: usize) -> Option<(usize, usize, usize, usize)> {
    let mut b: Option<(usize, usize, usize, usize)> = None;
    for i in (0..mask.len()).filter(|i| mask[*i] && drawn(*i)) {
        let (x, y) = (i % w, i / w);
        b = Some(b.map_or((x, y, x, y), |b| (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y))));
    }
    b
}
fn zone(mask: &[bool], w: usize) -> Option<[f32; 4]> { bounds(mask, |_| true, w).map(|b| [b.0 as f32, b.1 as f32, b.2 as f32 + 1.0, b.3 as f32 + 1.0]) }
impl Float {
    pub fn lift_raster(r: &mut Raster, mask: &[bool], cut: bool) -> Option<Float> {
        let zone = zone(mask, r.w as usize)?;
        let (x0, y0, x1, y1) = { let px = r.px.full(); bounds(mask, |i| px[i * 4 + 3] > 0, r.w as usize)? };
        let (w, h) = ((x1 - x0 + 1) as u32, (y1 - y0 + 1) as u32);
        let mut pm = crate::node_fx::blank(w, h);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let i = y * r.w as usize + x;
                if !mask[i] { continue }
                let o = ((y - y0) * w as usize + x - x0) * 4;
                pm.data_mut()[o..o + 4].copy_from_slice(&r.at(x as u32, y as u32));
                if cut { r.px.edit()[i * 4..i * 4 + 4].fill(0) }
            }
        }
        Some(Float { x: x0 as i32, y: y0 as i32, w, h, px: Pixels::Rgba(pm), m: Mat::ID, zone })
    }
    pub fn lift_cm(c: &mut Cm, mask: &[bool], cut: bool) -> Option<Float> {
        let zone = zone(mask, c.w as usize)?;
        let (x0, y0, x1, y1) = { let px = c.px.full(); bounds(mask, |i| px[i] != EMPTY, c.w as usize)? };
        let (w, h) = ((x1 - x0 + 1) as u32, (y1 - y0 + 1) as u32);
        let mut px = vec![EMPTY; (w * h) as usize];
        for y in y0..=y1 {
            for x in x0..=x1 {
                let i = y * c.w as usize + x;
                if !mask[i] { continue }
                px[(y - y0) * w as usize + x - x0] = c.px[i];
                if cut { c.px[i] = EMPTY }
            }
        }
        Some(Float { x: x0 as i32, y: y0 as i32, w, h, px: Pixels::Cm(px), m: Mat::ID, zone })
    }
    /// Where the pixels are laid. Only moved, mirrored or turned by quarters, they fall right on
    /// those of the drawing: they are copied as they are, not blended with their neighbours.
    fn laid(&self) -> (Mat, bool) {
        let mut m = self.m;
        let whole = m.0[..4].iter().all(|v| (v - v.round()).abs() < 1e-4) && (m.factor() - 1.0).abs() < 1e-3;
        if whole { for v in &mut m.0 { *v = v.round() } }
        (m, whole)
    }
    pub fn drop_raster(&self, r: &mut Raster) {
        let Pixels::Rgba(pm) = &self.px else { return };
        let (m, still) = self.laid();
        let q = tiny_skia::PixmapPaint { quality: if still { tiny_skia::FilterQuality::Nearest } else { tiny_skia::FilterQuality::Bicubic }, ..Default::default() };
        let m = m.mul(Mat::translate(self.x as f32, self.y as f32));
        if let Some(mut d) = tiny_skia::PixmapMut::from_bytes(r.px.edit(), r.w, r.h) { d.draw_pixmap(0, 0, pm.as_ref(), &q, m.skia(), None) }
    }
    /// Colour-mapped pixels cannot be interpolated, so they are resampled by nearest neighbour.
    pub fn drop_cm(&self, c: &mut Cm) {
        let Pixels::Cm(px) = &self.px else { return };
        let m = self.laid().0;
        let inv = m.inverse();
        let q: Vec<_> = [(0, 0), (self.w, 0), (0, self.h), (self.w, self.h)].iter().map(|p| m.apply(self.x as f32 + p.0 as f32, self.y as f32 + p.1 as f32)).collect();
        let lo = q.iter().fold((f32::MAX, f32::MAX), |a, b| (a.0.min(b.0), a.1.min(b.1)));
        let hi = q.iter().fold((f32::MIN, f32::MIN), |a, b| (a.0.max(b.0), a.1.max(b.1)));
        for y in (lo.1.floor().max(0.0) as i32)..(hi.1.ceil().min(c.h as f32) as i32) {
            for x in (lo.0.floor().max(0.0) as i32)..(hi.0.ceil().min(c.w as f32) as i32) {
                let (u, v) = inv.apply(x as f32 + 0.5, y as f32 + 0.5);
                let (u, v) = ((u - self.x as f32).floor() as i32, (v - self.y as f32).floor() as i32);
                if u < 0 || v < 0 || u >= self.w as i32 || v >= self.h as i32 { continue }
                let (i, p, t) = unpack(px[(v as u32 * self.w + u as u32) as usize]);
                if i == 0 && p == 0 { continue }
                let o = &mut c.px[(y as u32 * c.w + x as u32) as usize];
                let old = unpack(*o);
                *o = if t == 255 { pack(old.0, p, if old.2 < 255 && p == 0 { old.2 } else { 255 }) } else { pack(i, if p == 0 { old.1 } else { p }, t) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Box outline from 5 to 34 with an opening of `open` pixels in its right side.
    fn boxed(open: usize) -> Vec<bool> {
        (0..40 * 40).map(|i| {
            let (x, y) = (i % 40, i / 40);
            let on = (5..=34).contains(&x) && (5..=34).contains(&y) && (x == 5 || x == 34 || y == 5 || y == 34);
            !(on && !(x == 34 && (18..18 + open).contains(&y)))
        }).collect()
    }
    #[test]
    fn gap_closing_prevents_leaks() {
        let f = boxed(4);
        assert!(region(&f, 40, 40, 20, 20, 0)[0], "without gap closing the fill leaks");
        let m = region(&f, 40, 40, 20, 20, 8);
        assert!(!m[0] && !m[39 * 40 + 39]);
        assert!(m[20 * 40 + 20] && m[6 * 40 + 6] && m[33 * 40 + 6], "corners are reached");
    }
    #[test]
    fn toonz_fill_is_indexed_and_goes_under_lines() {
        let mut c = Cm::new(40, 40);
        for (i, f) in boxed(0).iter().enumerate() { if !f { c.px[i] = pack(1, 0, 0) } }
        c.px[20 * 40 + 6] = pack(1, 0, 180);
        assert!(c.fill(20, 20, 3, 0, Target::Areas));
        assert_eq!(unpack(c.px[20 * 40 + 20]), (0, 3, 255));
        assert_eq!(unpack(c.px[20 * 40 + 6]).1, 3);
        assert_eq!(unpack(c.px[0]).1, 0);
        assert!(c.fill(5, 10, 2, 0, Target::Lines));
        assert_eq!(unpack(c.px[10 * 40 + 34]).0, 2);
        let pal = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]];
        assert_eq!(Cm::color(c.px[20 * 40 + 20], &pal), [0, 0, 255, 255]);
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Cm>(&json).unwrap().px, c.px);
    }
    #[test]
    fn tape_bridges_a_broken_line() {
        let ink: Vec<bool> = (0..60 * 20).map(|i| { let (x, y) = (i % 60, i / 60); (9..=11).contains(&y) && ((4..25).contains(&x) || (33..56).contains(&x)) }).collect();
        let g = gaps(&ink, 60, 20, 14.0, 60.0);
        assert!(!g.is_empty());
        assert!(g.iter().all(|(a, b)| (a.0 - b.0).abs() < 14.0 && a.0.min(b.0) > 18.0 && a.0.max(b.0) < 40.0), "{g:?}");
        assert!(gaps(&ink, 60, 20, 4.0, 60.0).is_empty());
    }
    #[test]
    fn float_moves_pixels_of_both_kinds() {
        let mut r = Raster::new(20, 20);
        r.px.edit()[(5 * 20 + 5) * 4..][..4].copy_from_slice(&[9, 9, 9, 255]);
        let m = polygon(&[(2.0, 2.0), (9.0, 2.0), (9.0, 9.0), (2.0, 9.0)], 20, 20);
        let mut f = Float::lift_raster(&mut r, &m, true).unwrap();
        assert!(r.px.full().iter().all(|p| *p == 0));
        f.m = Mat::translate(4.0, 3.0);
        f.drop_raster(&mut r);
        assert_eq!(r.px[(8 * 20 + 9) * 4], 9);
        let mut c = Cm::new(20, 20);
        c.px[5 * 20 + 5] = pack(7, 0, 0);
        let mut f = Float::lift_cm(&mut c, &m, true).unwrap();
        f.m = Mat::translate(4.0, 3.0);
        f.drop_cm(&mut c);
        assert_eq!(unpack(c.px[8 * 20 + 9]).0, 7);
        assert_eq!(c.px[5 * 20 + 5], EMPTY);
    }
    #[test]
    fn ink_and_eraser_rules() {
        let p = Cm::ink_px(EMPTY, 255, 4, false, false);
        assert_eq!(unpack(p), (4, 0, 0));
        assert_eq!(Cm::ink_px(EMPTY, 255, 4, true, false), EMPTY);
        assert_eq!(Cm::ink_px(p, 255, 9, false, true), p);
        assert_eq!(unpack(Cm::erase_px(pack(4, 2, 0), 255, Target::Lines, None)), (0, 2, 255));
        assert_eq!(unpack(Cm::erase_px(pack(4, 2, 0), 255, Target::Areas, None)), (4, 0, 0));
        assert_eq!(Cm::erase_px(pack(4, 2, 0), 255, Target::Both, Some(5)), pack(4, 2, 0));
    }
}

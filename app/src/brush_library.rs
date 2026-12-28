//! Built-in brushes. Tips and grains are generated, so the library ships no binary assets.
use crate::brush_engine::{Blend, Brush, Filter, Glaze, GrainBlend, Tip};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

fn rnd(seed: &mut u32) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    (*seed >> 8) as f32 / (1u32 << 24) as f32
}

/// Tileable value noise.
fn noise(n: u32, octaves: &[(u32, f32)], contrast: f32, seed: u32) -> Arc<Tip> {
    let mut s = seed;
    let grids: Vec<(u32, f32, Vec<f32>)> =
        octaves.iter().map(|(c, a)| (*c, *a, (0..c * c).map(|_| rnd(&mut s)).collect())).collect();
    let total: f32 = octaves.iter().map(|o| o.1).sum();
    let mut d = Vec::with_capacity((n * n) as usize);
    for y in 0..n {
        for x in 0..n {
            let mut v = 0.0;
            for (c, a, g) in &grids {
                let (fx, fy) = (x as f32 * *c as f32 / n as f32, y as f32 * *c as f32 / n as f32);
                let (i, j) = (fx as u32, fy as u32);
                let (tx, ty) = (fx.fract(), fy.fract());
                let at = |i: u32, j: u32| g[((j % c) * c + i % c) as usize];
                let p = at(i, j) + (at(i + 1, j) - at(i, j)) * tx;
                let q = at(i, j + 1) + (at(i + 1, j + 1) - at(i, j + 1)) * tx;
                v += a * (p + (q - p) * ty);
            }
            let v = (v / total - 0.5) * contrast + 0.5;
            d.push((v.clamp(0.0, 1.0) * 255.0) as u8);
        }
    }
    Arc::new(Tip::new(n, n, d).expect("square tip"))
}

/// Built once: every caller shares the same texture.
macro_rules! once { ($e:expr) => {{ static T: OnceLock<Arc<Tip>> = OnceLock::new(); T.get_or_init(|| $e).clone() }} }
pub fn paper() -> Arc<Tip> {
    once!(noise(256, &[(128, 1.0), (64, 0.7), (256, 0.8)], 2.2, 7))
}
pub fn rough() -> Arc<Tip> { once!(noise(256, &[(32, 0.8), (64, 0.8), (128, 0.6)], 2.6, 23)) }
pub fn fine() -> Arc<Tip> { once!(noise(256, &[(256, 1.0)], 1.4, 91)) }
/// Charcoal on paper: fine tooth with a few clumps.
pub fn charcoal_grain() -> Arc<Tip> { once!(noise(256, &[(48, 0.6), (96, 0.9), (192, 0.7)], 2.2, 31)) }
pub fn blotch() -> Arc<Tip> { once!(noise(256, &[(8, 1.0), (16, 0.8), (64, 0.3)], 1.6, 55)) }
pub fn canvas_weave() -> Arc<Tip> { once!(weave()) }
fn weave() -> Arc<Tip> {
    let mut s = 3;
    let d = (0..128u32 * 128).map(|i| {
        let (x, y) = ((i % 128) as f32, (i / 128) as f32);
        let k = std::f32::consts::TAU / 8.0;
        let v = 0.5 + 0.22 * ((x * k).sin() + (y * k).sin()) + 0.15 * (rnd(&mut s) - 0.5);
        (v.clamp(0.0, 1.0) * 255.0) as u8
    }).collect();
    Arc::new(Tip::new(128, 128, d).expect("square tip"))
}

/// Tip made of antialiased discs `(x, y, r)` in 0..1, rendered by tiny-skia.
fn discs(n: u32, list: impl Iterator<Item = (f32, f32, f32, u8)>) -> Arc<Tip> {
    let mut pm = tiny_skia::Pixmap::new(n, n).expect("size");
    let s = n as f32;
    for (x, y, r, a) in list {
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(255, 255, 255, a);
        if let Some(p) = tiny_skia::PathBuilder::from_circle(x * s, y * s, r * s) {
            pm.fill_path(&p, &paint, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
        }
    }
    Arc::new(Tip::new(n, n, pm.pixels().iter().map(|p| p.alpha()).collect()).expect("square tip"))
}
fn spray(count: u32, r: f32, seed: u32) -> Arc<Tip> {
    let mut s = seed;
    discs(128, (0..count).map(move |_| {
        let (a, d) = (rnd(&mut s) * std::f32::consts::TAU, rnd(&mut s).powf(0.65) * 0.46);
        (0.5 + a.cos() * d, 0.5 + a.sin() * d, r * (0.4 + rnd(&mut s)), 120 + (rnd(&mut s) * 135.0) as u8)
    }))
}
fn bristles(count: u32, seed: u32) -> Arc<Tip> {
    let mut s = seed;
    discs(128, (0..count).map(move |i| {
        let y = 0.06 + 0.88 * (i as f32 + rnd(&mut s)) / count as f32;
        (0.45 + 0.1 * rnd(&mut s), y, 0.008 + 0.03 * rnd(&mut s), 90 + (rnd(&mut s) * 165.0) as u8)
    }))
}
/// Round or square shape eaten away by noise.
fn chalk(square: bool, erosion: f32, seed: u32) -> Arc<Tip> {
    let n = 128u32;
    let g = noise(n, &[(16, 0.7), (32, 0.8), (64, 0.8)], 2.4, seed);
    let d = (0..n * n).map(|i| {
        let (x, y) = ((i % n) as f32 / 63.5 - 1.0, (i / n) as f32 / 63.5 - 1.0);
        let r = if square { x.abs().max(y.abs() * 1.6) } else { x.hypot(y) };
        let edge = ((0.95 - r) * 6.0).clamp(0.0, 1.0);
        let v = edge - erosion * (1.0 - g.mips[0].2[i as usize] as f32 / 255.0);
        (v.clamp(0.0, 1.0) * 255.0) as u8
    }).collect();
    Arc::new(Tip::new(n, n, d).expect("square tip"))
}

/// A soft round stick: dense in the middle, fading out over most of its radius, with a crumbly rim.
fn soft_stick(seed: u32) -> Arc<Tip> {
    let n = 128u32;
    let g = noise(n, &[(16, 0.6), (32, 0.8), (64, 0.8)], 2.0, seed);
    let d = (0..n * n).map(|i| {
        let (x, y) = ((i % n) as f32 / 63.5 - 1.0, (i / n) as f32 / 63.5 - 1.0);
        let t = ((0.98 - x.hypot(y)) / 0.75).clamp(0.0, 1.0);
        let v = t * t * (3.0 - 2.0 * t) * (1.0 - 0.45 * (1.0 - g.mips[0].2[i as usize] as f32 / 255.0) * (1.0 - t));
        (v.clamp(0.0, 1.0) * 255.0) as u8
    }).collect();
    Arc::new(Tip::new(n, n, d).expect("soft tip"))
}

/// Stand-in for a stamp built into Procreate, which its files only name. None: a plain round tip.
pub fn stand_in_shape(name: &str) -> Option<Arc<Tip>> {
    let n = name.to_lowercase();
    let has = |l: &[&str]| l.iter().any(|k| n.contains(k));
    if has(&["block", "square", "flat"]) { Some(chalk(true, 0.3, 9)) }
    else if has(&["soft", "whisp", "smudge", "blur"]) { Some(once!(soft_stick(61))) }
    else if has(&["charcoal", "chalk", "pastel", "crayon", "pencil", "dry", "grunge", "rough", "artery"]) { Some(chalk(false, 0.5, 47)) }
    else if has(&["bristle", "hair", "oil", "acrylic", "fan"]) { Some(bristles(48, 21)) }
    else if has(&["spray", "splat", "spatter", "stipple", "drip", "speckle", "noise"]) { Some(spray(90, 0.03, 17)) }
    else if has(&["square", "flat", "block", "marker"]) { Some(chalk(true, 0.12, 9)) }
    else { None }
}
/// Stand-in for a grain built into Procreate. None: no grain at all.
pub fn stand_in_grain(name: &str) -> Option<Arc<Tip>> {
    let n = name.to_lowercase();
    let has = |l: &[&str]| l.iter().any(|k| n.contains(k));
    if has(&["blank", "solid", "none"]) { None }
    else if has(&["canvas", "linen", "weave", "fabric"]) { Some(canvas_weave()) }
    else if has(&["charcoal", "vine", "willow", "graphite", "6b"]) { Some(charcoal_grain()) }
    else if has(&["rough", "grunge", "stone", "concrete", "wood", "burnt", "corse", "coarse"]) { Some(rough()) }
    else if has(&["noise", "fine", "dust"]) { Some(fine()) }
    else if has(&["water", "cloud", "wash", "blotch"]) { Some(blotch()) }
    else { Some(paper()) }
}

pub const CATEGORIES: [&str; 5] =
    ["Sketch / Pencil", "Ink / Liner", "Paint / Watercolor", "Charcoal / Texture", "Airbrush / Soft"];

pub fn defaults() -> Vec<Brush> {
    let mut v = vec![];
    let mut add = |cat: usize, name: &str, f: &dyn Fn(&mut Brush)| {
        let mut b = Brush { name: name.into(), category: CATEGORIES[cat].into(), ..Default::default() };
        f(&mut b);
        // No preset trails behind the pen: smoothing is there to switch on, never on by default.
        (b.smoothing, b.stabilize, b.motion_filter) = (0.0, 0.0, 0.0);
        v.push(b);
    };
    let (pa, ro, fi, bl, cv) = (paper(), rough(), fine(), blotch(), canvas_weave());
    let steep = [0.0, 0.5, 0.75, 0.9, 1.0];
    let soft = [0.0, 0.08, 0.25, 0.55, 1.0];

    // Every preset sets what makes it itself; the rest is the engine's defaults. Pencils sit on
    // paper tooth (texturized grain), dry media roll their grain (moving), inks taper, wet media mix.
    let paper = |b: &mut Brush, g: &Arc<Tip>, depth: f32, mode: GrainBlend| { b.grain = Some(g.clone()); b.grain_depth = depth; b.grain_moving = false; b.grain_blend = Some(mode) };
    let rolling = |b: &mut Brush, g: &Arc<Tip>, depth: f32, mode: GrainBlend| { b.grain = Some(g.clone()); b.grain_depth = depth; b.grain_moving = true; b.grain_movement = 0.6; b.grain_blend = Some(mode) };

    add(0, "HB Pencil", &|b| { b.size = 6.0; b.hardness = 0.6; b.p_size = 0.4; b.p_opacity = 0.8; b.flow = 0.6; b.smoothing = 0.25; b.taper = 12.0; b.taper_end = 12.0; b.tip_size = 0.4; paper(b, &pa, 0.55, GrainBlend::Subtract); b.grain_depth_min = 0.6; });
    add(0, "2B Soft Pencil", &|b| { b.size = 10.0; b.hardness = 0.4; b.p_size = 0.5; b.p_flow = 0.8; b.flow = 0.45; b.taper = 16.0; b.taper_end = 16.0; b.tip_size = 0.35; paper(b, &pa, 0.6, GrainBlend::Multiply); b.grain_depth_min = 0.4; });
    add(0, "6B Shading", &|b| { b.size = 34.0; b.hardness = 0.3; b.roundness = 0.55; b.angle = 45.0; b.p_opacity = 0.8; b.flow = 0.25; b.spacing = 0.05; paper(b, &pa, 0.6, GrainBlend::SoftLight); b.grain_scale = 1.4; b.grain_depth_min = 0.5; });
    add(0, "Mechanical Pencil", &|b| { b.size = 3.0; b.hardness = 0.8; b.p_opacity = 0.6; b.smoothing = 0.35; b.motion_filter = 0.2; b.motion_expression = 0.3; paper(b, &fi, 0.35, GrainBlend::Subtract); });
    add(0, "Blue Rough", &|b| { b.size = 7.0; b.hardness = 0.5; b.opacity = 0.5; b.p_size = 0.6; b.flow = 0.7; b.blend = Blend::Multiply; paper(b, &pa, 0.4, GrainBlend::Multiply); });
    add(0, "Coloured Pencil", &|b| { b.size = 12.0; b.tip = Some(chalk(false, 0.6, 12)); b.rot_jitter = 1.0; b.spacing = 0.12; b.flow = 0.5; b.p_opacity = 0.6; b.light_jitter = 0.04; paper(b, &pa, 0.45, GrainBlend::LinearBurn); b.grain_depth_min = 0.5; });

    add(1, "Studio Pen", &|b| { b.size = 8.0; b.hardness = 1.0; b.p_size = 0.85; b.smoothing = 0.5; b.stabilize = 0.15; b.pressure_curve = steep; b.taper = 20.0; b.taper_end = 24.0; b.tip_size = 0.1; b.taper_classic = false; });
    add(1, "Monoline", &|b| { b.size = 6.0; b.hardness = 1.0; b.smoothing = 0.5; b.stabilize = 0.2; });
    add(1, "G-Pen", &|b| { b.size = 14.0; b.hardness = 1.0; b.p_size = 1.0; b.pressure_curve = soft; b.smoothing = 0.45; b.spacing = 0.04; b.taper = 24.0; b.taper_end = 36.0; b.tip_size = 0.05; b.tip_sharpness = 1.6; });
    add(1, "Brush Pen", &|b| { b.size = 26.0; b.hardness = 1.0; b.p_size = 1.0; b.v_size = 0.35; b.taper = 40.0; b.taper_end = 60.0; b.tip_size = 0.05; b.taper_classic = false; b.spacing = 0.03; b.smoothing = 0.4; });
    add(1, "Calligraphy", &|b| { b.size = 22.0; b.hardness = 1.0; b.roundness = 0.18; b.angle = -40.0; b.spacing = 0.03; b.oriented = true; b.smoothing = 0.35; });
    add(1, "Dry Ink", &|b| { b.size = 18.0; b.tip = Some(chalk(false, 0.35, 31)); b.follow = true; b.p_size = 0.8; b.spacing = 0.05; b.falloff = 0.15; rolling(b, &ro, 0.35, GrainBlend::Subtract); b.grain_rot_follow = true; });
    add(1, "Technical Liner", &|b| { b.size = 3.0; b.hardness = 1.0; b.smoothing = 0.7; b.motion_filter = 0.3; b.filter = Filter::Improved; });
    add(1, "Marker", &|b| { b.size = 28.0; b.tip = Some(chalk(true, 0.04, 9)); b.roundness = 0.6; b.angle = 30.0; b.oriented = true; b.glaze = Glaze::Uniform; b.opacity = 0.75; b.blend = Blend::Multiply; b.spacing = 0.04; b.taper_end = 10.0; b.tip_opacity = 0.6; });

    add(2, "Watercolor Wash", &|b| { b.size = 70.0; b.hardness = 0.55; b.opacity = 0.45; b.flow = 0.3; b.wet_edges = 1.0; b.burnt_edges = 0.2; b.luminance = true; b.p_opacity = 0.4; b.blend = Blend::Multiply; b.size_jitter = 0.15; paper(b, &bl, 0.25, GrainBlend::SoftLight); b.grain_auto_offset = true; });
    add(2, "Watercolor Detail", &|b| { b.size = 24.0; b.hardness = 0.7; b.opacity = 0.6; b.flow = 0.4; b.wet_edges = 0.8; b.burnt_edges = 0.1; b.luminance = true; b.p_size = 0.7; b.taper = 20.0; b.taper_end = 20.0; b.blend = Blend::Multiply; });
    add(2, "Gouache", &|b| { b.size = 36.0; b.tip = Some(chalk(true, 0.2, 77)); b.follow = true; b.spacing = 0.06; b.p_size = 0.3; b.p_flow = 0.5; b.glaze = Glaze::Heavy; paper(b, &cv, 0.2, GrainBlend::Overlay); });
    add(2, "Oil Bristle", &|b| { b.size = 48.0; b.tip = Some(bristles(34, 11)); b.follow = true; b.spacing = 0.02; b.flow = 0.8; b.p_size = 0.3; b.wet = 0.35; b.charge = 0.8; b.blur = 0.2; b.wet_jitter = 0.2; });
    add(2, "Wet Blender", &|b| { b.size = 40.0; b.hardness = 0.4; b.wet = 0.95; b.dilution = 1.0; b.flow = 0.6; b.spacing = 0.05; b.blur = 0.5; });
    add(2, "Wet Acrylic", &|b| { b.size = 42.0; b.tip = Some(bristles(60, 5)); b.follow = true; b.wet = 0.55; b.grade = 0.3; b.spacing = 0.03; b.flow = 0.7; paper(b, &cv, 0.15, GrainBlend::Multiply); });
    add(2, "Flat Fill", &|b| { b.size = 60.0; b.hardness = 1.0; b.glaze = Glaze::Heavy; });

    add(3, "Willow Charcoal", &|b| { b.size = 28.0; b.tip = Some(chalk(false, 0.8, 3)); b.rot_jitter = 1.0; b.spacing = 0.08; b.flow = 0.4; b.p_opacity = 0.7; rolling(b, &ro, 0.45, GrainBlend::Subtract); b.grain_movement = 0.3; b.grain_depth_jitter = 0.3; b.grain_streak = 0.3; });
    add(3, "Charcoal Block", &|b| { b.size = 70.0; b.tip = Some(chalk(true, 0.7, 41)); b.follow = true; b.spacing = 0.05; b.flow = 0.3; paper(b, &ro, 0.5, GrainBlend::LinearBurn); });
    add(3, "Conté", &|b| { b.size = 16.0; b.tip = Some(chalk(true, 0.6, 19)); b.rot_jitter = 0.15; b.spacing = 0.08; b.flow = 0.6; paper(b, &pa, 0.4, GrainBlend::Overlay); b.grain_contrast = 0.5; });
    add(3, "Pastel", &|b| { b.size = 44.0; b.tip = Some(chalk(false, 0.5, 66)); b.rot_jitter = 1.0; b.flow = 0.5; b.p_opacity = 0.5; b.light_jitter = 0.05; paper(b, &cv, 0.5, GrainBlend::Subtract); b.grain_depth_min = 0.5; });
    add(3, "Splatter", &|b| { b.size = 60.0; b.tip = Some(spray(26, 0.03, 8)); b.scatter = 0.6; b.count = 2; b.count_jitter = 0.5; b.spacing = 0.5; b.rot_jitter = 1.0; b.size_jitter = 0.6; b.flip_x = true; b.flip_y = true; });
    add(3, "Sponge", &|b| { b.size = 64.0; b.tip = Some(chalk(false, 1.1, 87)); b.scatter = 0.15; b.rot_jitter = 1.0; b.random_start = true; b.flip_x = true; b.spacing = 0.25; b.opacity_jitter = 0.4; });
    add(3, "Stipple", &|b| { b.size = 40.0; b.tip = Some(spray(60, 0.012, 14)); b.rot_jitter = 1.0; b.spacing = 0.3; b.p_opacity = 0.5; b.count_jitter = 0.3; });

    add(4, "Soft Airbrush", &|b| { b.size = 90.0; b.hardness = 0.0; b.flow = 0.12; b.spacing = 0.04; b.p_flow = 0.8; b.smoothing = 0.3; });
    add(4, "Medium Airbrush", &|b| { b.size = 60.0; b.hardness = 0.35; b.flow = 0.2; b.spacing = 0.04; b.p_flow = 0.7; });
    add(4, "Grain Spray", &|b| { b.size = 80.0; b.tip = Some(spray(420, 0.006, 33)); b.rot_jitter = 1.0; b.spacing = 0.12; b.flow = 0.35; b.p_flow = 0.6; });
    add(4, "Glow", &|b| { b.size = 70.0; b.hardness = 0.0; b.flow = 0.1; b.spacing = 0.05; b.blend = Blend::Add; b.luminance = true; });
    add(4, "Soft Shadow", &|b| { b.size = 80.0; b.hardness = 0.0; b.flow = 0.12; b.opacity = 0.6; b.spacing = 0.05; b.blend = Blend::Multiply; });

    v
}

fn store() -> Option<PathBuf> { Some(crate::prefs::data_dir()?.join("brushes.json")) }

pub fn load() -> Vec<Brush> {
    match store().and_then(|p| std::fs::read_to_string(p).ok()) {
        Some(t) => parse(&t),
        None => defaults(),
    }
}
/// The built-in presets with the user's changes, then the user's own brushes. Brushes are read
/// one by one: a brush that cannot be read is left out, not all the others. The first files
/// held only a list of the user's brushes.
fn parse(t: &str) -> Vec<Brush> {
    let mut v = defaults();
    let read = |list: Vec<serde_json::Value>| list.into_iter().filter_map(|v| serde_json::from_value::<Brush>(v).ok()).map(Brush::sane).collect::<Vec<_>>();
    let (edited, user) = match serde_json::from_str::<serde_json::Value>(t) {
        Ok(serde_json::Value::Array(list)) => (vec![], read(list)),
        Ok(serde_json::Value::Object(mut o)) => {
            let mut take = |k: &str| match o.remove(k) { Some(serde_json::Value::Array(l)) => read(l), _ => vec![] };
            (take("edited"), take("user"))
        }
        _ => (vec![], vec![]),
    };
    for e in edited {
        match v.iter_mut().find(|b| !b.imported && b.name == e.name) {
            Some(slot) => *slot = Brush { imported: false, ..e },
            None => v.push(Brush { imported: true, ..e }),
        }
    }
    v.extend(user.into_iter().map(|b| Brush { imported: true, ..b }));
    v
}
/// What is written: the built-in presets that were changed (by their name), and the user's own
/// brushes. A built-in preset given another name is kept as one of the user's.
fn store_json(all: &[Brush]) -> Result<String, String> {
    let base = defaults();
    let (mut edited, mut user) = (vec![], vec![]);
    for b in all {
        if b.imported { user.push(b.clone()); continue }
        match base.iter().find(|d| d.name == b.name) {
            Some(d) if d == b => {}
            Some(_) => edited.push(b.clone()),
            None => user.push(Brush { imported: true, ..b.clone() }),
        }
    }
    let doc = serde_json::json!({ "version": 2, "edited": edited, "user": user });
    serde_json::to_string(&doc).map_err(|e| e.to_string())
}
pub fn save(all: &[Brush]) -> Result<(), String> {
    let p = store().ok_or("no settings folder")?;
    let text = store_json(all)?;
    std::fs::create_dir_all(p.parent().unwrap_or(&p)).map_err(|e| e.to_string())?;
    // Written beside, then moved over: a crash mid-write never loses the brushes.
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes_to_any_brush_are_kept() {
        let mut all = defaults();
        let n = all.len();
        (all[0].size, all[0].opacity) = (77.0, 0.4);
        all.push(Brush { name: "Mine".into(), size: 5.0, imported: true, ..Default::default() });
        all[3].name = "Renamed".into();
        let back = parse(&store_json(&all).unwrap());
        assert_eq!((back[0].size, back[0].opacity, back[0].imported), (77.0, 0.4, false), "an edited preset stays in its place");
        assert!(back[1] == defaults()[1], "untouched presets come from code");
        assert!(back.iter().any(|b| b.name == "Mine" && b.size == 5.0 && b.imported));
        assert!(back.iter().any(|b| b.name == "Renamed") && back[3].name == defaults()[3].name, "a renamed preset is kept as the user's");
        assert_eq!(back.len(), n + 2);
        // The first files: a plain list of the user's brushes.
        let old = serde_json::to_string(&vec![Brush { name: "Old".into(), ..Default::default() }]).unwrap();
        let v = parse(&old);
        assert_eq!((v.len(), v[n].name.as_str(), v[n].imported), (n + 1, "Old", true));
        assert_eq!(parse("not json").len(), n);
    }
    #[test]
    fn every_preset_paints_erases_and_survives_a_round_trip() {
        use crate::brush_engine::Stroke;
        let (w, h) = (160usize, 60usize);
        let line = |b: &Brush, px: &mut Vec<u8>| {
            let mut s = Stroke::new(b, [30, 60, 160, 255], w as u32, h as u32, &px.clone());
            for i in 0..=40 { s.add(px, 10.0 + i as f32 * 3.5, 30.0 + (i as f32 * 0.3).sin() * 6.0, 0.4 + 0.6 * (i as f32 / 40.0 * 3.14).sin(), 0.016); }
            s.finish(px, 150.0, 30.0);
        };
        let ink = |px: &[u8]| px.chunks(4).map(|p| p[3] as u32).sum::<u32>();
        let mut names = std::collections::HashSet::new();
        for b in defaults() {
            assert!(names.insert(b.name.clone()), "{} twice", b.name);
            assert!(b.clone().sane() == b, "{}: a preset needs no repair", b.name);
            // Wet brushes paint into what is there: they get a canvas with paint on it.
            let mut px = if b.wet > 0.0 { vec![200; w * h * 4] } else { vec![0; w * h * 4] };
            let before = ink(&px);
            line(&b, &mut px);
            if b.wet == 0.0 { assert!(ink(&px) > before + 20_000, "{} paints: {}", b.name, ink(&px)) }
            else { assert!(px != vec![200; w * h * 4], "{} mixes", b.name) }
            // The eraser with the same stamp takes most of it away again.
            let full = vec![255u8; w * h * 4];
            let mut e = full.clone();
            line(&Brush { blend: Blend::Erase, wet: 0.0, ..b.clone() }, &mut e);
            assert!(ink(&e) < ink(&full) - 20_000, "{} erases", b.name);
            let json = serde_json::to_string(&b).unwrap();
            assert!(serde_json::from_str::<Brush>(&json).unwrap() == b, "{} is saved whole", b.name);
        }
    }
    #[test]
    fn a_damaged_saved_brush_does_not_lose_the_others() {
        let good = serde_json::to_value(Brush { name: "Mine".into(), size: 0.0, ..Default::default() }).unwrap();
        let t = serde_json::to_string(&serde_json::json!([good, {"name": 5, "tip": "not a tip"}])).unwrap();
        let n = defaults().len();
        let v = parse(&t);
        assert!(v.len() == n + 1 && v[n].name == "Mine" && v[n].size > 0.0 && v[n].imported);
    }
    #[test]
    fn every_brush_marks_its_preview() {
        for b in defaults() {
            assert!(CATEGORIES.contains(&b.category.as_str()));
            let px = crate::brush_engine::preview(&b, 160, 48);
            let distinct = px.chunks(4).collect::<std::collections::HashSet<_>>().len();
            assert!(distinct > 3, "{} leaves no visible mark", b.name);
            assert!(px.chunks(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]), "{}", b.name);
        }
    }
}

//! Raster brush pipeline: stamp placement, dynamics, grain and stroke compositing.
//!
//! Dry brushes accumulate coverage in a stroke buffer that is composited over a snapshot of the
//! drawing, so overlapping stamps of one stroke never exceed its opacity. Wet brushes pick up and
//! deposit colour directly on the drawing.
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// 8-bit coverage image with box-filtered mips for clean downscaling.
#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "TipFile", into = "TipFile")]
pub struct Tip { pub mips: Vec<(u32, u32, Vec<u8>)> }

#[derive(Serialize, Deserialize)]
struct TipFile { w: u32, h: u32, data: String }
impl From<Tip> for TipFile {
    fn from(t: Tip) -> Self {
        let (w, h, d) = &t.mips[0];
        TipFile { w: *w, h: *h, data: base64::engine::general_purpose::STANDARD.encode(d) }
    }
}
impl TryFrom<TipFile> for Tip {
    type Error = String;
    fn try_from(f: TipFile) -> Result<Self, String> {
        let d = base64::engine::general_purpose::STANDARD.decode(f.data).map_err(|e| e.to_string())?;
        Tip::new(f.w, f.h, d).ok_or("bad tip size".into())
    }
}
impl PartialEq for Tip { fn eq(&self, o: &Self) -> bool { self.mips[0] == o.mips[0] } }

impl Tip {
    pub fn new(w: u32, h: u32, data: Vec<u8>) -> Option<Tip> {
        if w == 0 || h == 0 || data.len() != w as usize * h as usize { return None }
        let mut mips = vec![(w, h, data)];
        while let Some((w, h, d)) = mips.last().filter(|m| m.0 > 2 && m.1 > 2) {
            let (nw, nh) = (w / 2, h / 2);
            let mut out = Vec::with_capacity((nw * nh) as usize);
            for y in 0..nh {
                for x in 0..nw {
                    let i = (y * 2 * w + x * 2) as usize;
                    let s = d[i] as u32 + d[i + 1] as u32 + d[i + *w as usize] as u32 + d[i + *w as usize + 1] as u32;
                    out.push((s / 4) as u8);
                }
            }
            mips.push((nw, nh, out));
        }
        Some(Tip { mips })
    }
    fn mip(&self, size: f32) -> &(u32, u32, Vec<u8>) {
        self.mips.iter().rev().find(|m| m.0.max(m.1) as f32 >= size).unwrap_or(&self.mips[0])
    }
    /// Bilinear, wrapping; used for grain. `step` is the distance between two samples: large
    /// textures shown small are read from a smaller copy, so they never alias.
    fn wrap(&self, x: f32, y: f32, step: f32) -> f32 {
        let l = (step.max(1.0).log2().round() as usize).min(self.mips.len() - 1);
        let (w, h, d) = &self.mips[l];
        let (x, y) = (x * *w as f32 / self.mips[0].0 as f32, y * *h as f32 / self.mips[0].1 as f32);
        let (fx, fy) = (x.floor(), y.floor());
        let (tx, ty) = (x - fx, y - fy);
        let at = |dx: i32, dy: i32| {
            let i = (fx as i32 + dx).rem_euclid(*w as i32) as u32;
            let j = (fy as i32 + dy).rem_euclid(*h as i32) as u32;
            d[(j * w + i) as usize] as f32
        };
        let a = at(0, 0) + (at(1, 0) - at(0, 0)) * tx;
        let b = at(0, 1) + (at(1, 1) - at(0, 1)) * tx;
        (a + (b - a) * ty) / 255.0
    }
}

/// Bilinear with zero outside; u, v in 0..1.
fn sample((w, h, d): &(u32, u32, Vec<u8>), u: f32, v: f32) -> f32 {
    let (x, y) = (u * *w as f32 - 0.5, v * *h as f32 - 0.5);
    let (fx, fy) = (x.floor(), y.floor());
    let (tx, ty) = (x - fx, y - fy);
    let at = |dx: i32, dy: i32| {
        let (i, j) = (fx as i32 + dx, fy as i32 + dy);
        if i < 0 || j < 0 || i >= *w as i32 || j >= *h as i32 { 0.0 } else { d[(j as u32 * w + i as u32) as usize] as f32 }
    };
    let a = at(0, 0) + (at(1, 0) - at(0, 0)) * tx;
    let b = at(0, 1) + (at(1, 1) - at(0, 1)) * tx;
    (a + (b - a) * ty) / 255.0
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Blend { Normal, Multiply, Screen, Overlay, Add, Darken, Lighten, ColorDodge, ColorBurn, SoftLight, Behind, Erase }
impl Blend {
    pub const ALL: [Blend; 12] = [
        Blend::Normal, Blend::Multiply, Blend::Screen, Blend::Overlay, Blend::Add, Blend::Darken, Blend::Lighten,
        Blend::ColorDodge, Blend::ColorBurn, Blend::SoftLight, Blend::Behind, Blend::Erase,
    ];
}

/// Response curve: five values at inputs 0, 0.25, 0.5, 0.75, 1.
pub type Response = [f32; 5];
pub const LINEAR: Response = [0.0, 0.25, 0.5, 0.75, 1.0];
pub fn respond(c: &Response, t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0) * 4.0;
    let i = (x as usize).min(3);
    c[i] + (c[i + 1] - c[i]) * (x - i as f32)
}

/// How paint builds up within one stroke, as Procreate names it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Glaze {
    /// Stamps build up softly towards the opacity, by their flow.
    #[default]
    Light,
    /// Every stamp lays the same amount: overlaps do not darken.
    Uniform,
    /// Like Light, building up faster.
    Intense,
    /// Full coverage at once, whatever the flow.
    Heavy,
}

/// How the grain changes the stamp's coverage.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum GrainBlend { Subtract, Multiply, LinearBurn, ColorBurn, Overlay, SoftLight, LinearLight }
impl GrainBlend {
    pub const ALL: [GrainBlend; 7] = [GrainBlend::Multiply, GrainBlend::Subtract, GrainBlend::LinearBurn, GrainBlend::ColorBurn, GrainBlend::Overlay, GrainBlend::SoftLight, GrainBlend::LinearLight];
    pub fn name(self) -> &'static str {
        match self {
            GrainBlend::Subtract => "Subtract", GrainBlend::Multiply => "Multiply", GrainBlend::LinearBurn => "Linear Burn", GrainBlend::ColorBurn => "Color Burn",
            GrainBlend::Overlay => "Overlay", GrainBlend::SoftLight => "Soft Light", GrainBlend::LinearLight => "Linear Light",
        }
    }
    /// Coverage `a` through grain value `t`, at depth `d`.
    pub fn apply(self, a: f32, t: f32, d: f32) -> f32 {
        let f = match self {
            GrainBlend::Subtract => return (a - d * (1.0 - t)).max(0.0),
            GrainBlend::Multiply => return a * (1.0 - d * (1.0 - t)),
            GrainBlend::LinearBurn => a + t - 1.0,
            GrainBlend::ColorBurn => if t <= 1e-3 { 0.0 } else { 1.0 - (1.0 - a) / t },
            GrainBlend::Overlay => if a < 0.5 { 2.0 * a * t } else { 1.0 - 2.0 * (1.0 - a) * (1.0 - t) },
            GrainBlend::SoftLight => (1.0 - 2.0 * t) * a * a + 2.0 * t * a,
            GrainBlend::LinearLight => a + 2.0 * t - 1.0,
        };
        // Never more than the stamp itself: grain only takes away.
        (a + (f.clamp(0.0, 1.0) - a) * d).clamp(0.0, a)
    }
}
/// How a stamp image is read when it is drawn smaller or larger than it is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Filter {
    /// Blended between pixels.
    #[default]
    Classic,
    /// From a sharper copy, then blended: crisper small stamps.
    Improved,
    /// Nearest pixel: hard, pixel-art edges.
    None,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brush {
    pub name: String,
    pub category: String,
    pub author: String,
    pub notes: String,
    /// None = procedural round tip using `hardness`.
    pub tip: Option<Arc<Tip>>,
    pub size: f32,
    pub hardness: f32,
    pub roundness: f32,
    pub angle: f32,
    pub follow: bool,
    /// Sharpens a stamp image's edges, 0..1 (round tips use `hardness`).
    pub stamp_hardness: f32,
    pub filter: Filter,
    // ---- stroke path
    /// Fractions of the stamp size.
    pub spacing: f32,
    pub spacing_jitter: f32,
    pub scatter: f32,
    /// The stroke fades out along its length, 0..1.
    pub falloff: f32,
    pub count: u32,
    pub count_jitter: f32,
    // ---- stabilisation
    /// Smooth of the Tool Properties, from 0 to 1. Strokes drawn in the viewer are steadied before
    /// they reach the engine (`canvas::Steady`), which then gets 0 here.
    pub smoothing: f32,
    /// Averages the pen over time; eased off with speed too.
    pub stabilize: f32,
    /// Set once the brush has been through the change from trailing StreamLine to the smoothing
    /// above. Brushes saved before it, which lack the field, get their trailing settings cleared.
    #[serde(default)]
    pub trail_free: bool,
    /// Motion filtering: removes the small shakes; `motion_expression` keeps some of them.
    pub motion_filter: f32,
    pub motion_expression: f32,
    // ---- taper
    /// Start and end of the taper, in pixels.
    pub taper: f32,
    pub taper_end: f32,
    /// Size and opacity at the very tip, 0..1.
    pub tip_size: f32,
    pub tip_opacity: f32,
    /// Straight taper instead of an eased one.
    pub taper_classic: bool,
    /// Above 1 the tip stays thin longer and ends in a finer point.
    pub tip_sharpness: f32,
    // ---- shape
    pub rot_jitter: f32,
    pub roundness_jitter: f32,
    pub flip_x: bool,
    pub flip_y: bool,
    /// Each stroke starts at a random angle.
    pub random_start: bool,
    /// The angle stays put on screen when the view turns.
    pub oriented: bool,
    pub size_jitter: f32,
    pub opacity_jitter: f32,
    // ---- paint
    pub opacity: f32,
    pub flow: f32,
    pub glaze: Glaze,
    pub blend: Blend,
    pub wet_edges: f32,
    /// Darker rims where coverage fades.
    pub burnt_edges: f32,
    // ---- dynamics: how much pressure / speed reduce each property, 0..1
    pub p_size: f32,
    pub p_opacity: f32,
    pub p_flow: f32,
    /// Light pressure softens the edge.
    pub p_bleed: f32,
    /// Smooths the pressure itself.
    pub p_smoothing: f32,
    pub v_size: f32,
    pub v_opacity: f32,
    pub pressure_curve: Response,
    pub velocity_curve: Response,
    /// Pen tilt: how far from upright it starts to count, in degrees, and what it changes: a
    /// leaning pen paints wider, fainter and softer, or turns the stamp to where it leans.
    pub tilt_angle: f32,
    pub tilt_size: f32,
    pub tilt_opacity: f32,
    pub tilt_flow: f32,
    pub tilt_bleed: f32,
    pub tilt_azimuth: bool,
    // ---- grain
    pub grain: Option<Arc<Tip>>,
    pub grain_scale: f32,
    pub grain_depth: f32,
    /// Grain moves with the stamp instead of being fixed to the paper.
    pub grain_moving: bool,
    /// The grain scales the stamp's coverage, so soft stamps keep some everywhere; otherwise it is
    /// subtracted and eats into them.
    pub grain_multiply: bool,
    /// The grain grows and shrinks with the brush.
    pub grain_follow_size: bool,
    pub grain_rotation: f32,
    pub grain_contrast: f32,
    pub grain_brightness: f32,
    /// Moving grain: 0 stamps the same patch every time, 1 rolls it along the stroke at the pen's
    /// pace, up to 3 drags it faster than the pen.
    pub grain_movement: f32,
    /// Stretches moving grain along the stroke into streaks, 0..1.
    pub grain_streak: f32,
    /// Grain turns with the stroke, or at random for each stamp.
    pub grain_rot_follow: bool,
    pub grain_rot_jitter: f32,
    /// Share of the depth left at the lightest pressure (1: pressure does not change it).
    pub grain_depth_min: f32,
    pub grain_depth_jitter: f32,
    /// Texturized grain: where the texture starts, and a new random start for each stroke.
    pub grain_offset: [f32; 2],
    pub grain_auto_offset: bool,
    /// None in files written before blend modes existed: `grain_multiply` decides.
    pub grain_blend: Option<GrainBlend>,
    // ---- wet mix
    /// Pull: how much paint already there is picked up.
    pub wet: f32,
    pub dilution: f32,
    /// How much paint the brush carries back, and how strongly it lays it.
    pub charge: f32,
    pub attack: f32,
    /// Light pressure carries less paint.
    pub grade: f32,
    /// Paint picked up is blurred over this share of the stamp.
    pub blur: f32,
    /// Pull varies from stamp to stamp.
    pub wet_jitter: f32,
    /// Colours mix in linear light, as paint does, instead of on screen values.
    pub luminance: bool,
    // ---- colour dynamics: each stamp, each stroke, and with pressure
    pub hue_jitter: f32,
    pub sat_jitter: f32,
    pub light_jitter: f32,
    pub dark_jitter: f32,
    pub stroke_hue_jitter: f32,
    pub stroke_sat_jitter: f32,
    pub stroke_light_jitter: f32,
    pub stroke_dark_jitter: f32,
    pub secondary: [u8; 3],
    pub secondary_jitter: f32,
    pub p_hue: f32,
    pub p_sat: f32,
    pub p_light: f32,
    pub p_secondary: f32,
    // ---- limits and behaviour
    pub min_size: f32,
    pub max_size: f32,
    pub min_opacity: f32,
    pub max_opacity: f32,
    /// The eraser uses this brush's stamp and grain; otherwise a plain round tip.
    pub erase_own: bool,
    /// The brush list shows one stamp instead of a stroke.
    pub preview_stamp: bool,
    #[serde(skip)]
    pub lock_alpha: bool,
    /// Turn of the view when the stroke starts, for `oriented` brushes. Radians.
    #[serde(skip)]
    pub screen_rot: f32,
    pub imported: bool,
}
impl Default for Brush {
    fn default() -> Self {
        Self {
            name: "Brush".into(), category: "Ink / Liner".into(), author: String::new(), notes: String::new(), tip: None, size: 12.0, hardness: 0.95, roundness: 1.0,
            angle: 0.0, follow: false, stamp_hardness: 0.0, filter: Filter::Classic, spacing: 0.08, spacing_jitter: 0.0, scatter: 0.0, falloff: 0.0, count: 1, count_jitter: 0.0,
            smoothing: 0.0, stabilize: 0.0, trail_free: true, motion_filter: 0.0, motion_expression: 0.0,
            taper: 0.0, taper_end: 0.0, tip_size: 0.15, tip_opacity: 1.0, taper_classic: true, tip_sharpness: 1.0,
            rot_jitter: 0.0, roundness_jitter: 0.0, flip_x: false, flip_y: false, random_start: false, oriented: false, size_jitter: 0.0, opacity_jitter: 0.0,
            opacity: 1.0, flow: 1.0, glaze: Glaze::Light, blend: Blend::Normal, wet_edges: 0.0, burnt_edges: 0.0,
            p_size: 0.0, p_opacity: 0.0, p_flow: 0.0, p_bleed: 0.0, p_smoothing: 0.0, v_size: 0.0, v_opacity: 0.0,
            pressure_curve: LINEAR, velocity_curve: LINEAR, tilt_angle: 0.0, tilt_size: 0.0, tilt_opacity: 0.0, tilt_flow: 0.0, tilt_bleed: 0.0, tilt_azimuth: false,
            grain: None, grain_scale: 1.0, grain_depth: 0.0, grain_moving: false, grain_multiply: false, grain_follow_size: false,
            grain_rotation: 0.0, grain_contrast: 0.0, grain_brightness: 0.0,
            grain_movement: 0.5, grain_streak: 0.0, grain_rot_follow: false, grain_rot_jitter: 0.0, grain_depth_min: 1.0, grain_depth_jitter: 0.0, grain_offset: [0.0; 2], grain_auto_offset: false, grain_blend: None,
            wet: 0.0, dilution: 0.0, charge: 1.0, attack: 1.0, grade: 0.0, blur: 0.0, wet_jitter: 0.0, luminance: false,
            hue_jitter: 0.0, sat_jitter: 0.0, light_jitter: 0.0, dark_jitter: 0.0,
            stroke_hue_jitter: 0.0, stroke_sat_jitter: 0.0, stroke_light_jitter: 0.0, stroke_dark_jitter: 0.0,
            secondary: [255, 255, 255], secondary_jitter: 0.0, p_hue: 0.0, p_sat: 0.0, p_light: 0.0, p_secondary: 0.0,
            min_size: 0.5, max_size: 2000.0, min_opacity: 0.0, max_opacity: 1.0, erase_own: true, preview_stamp: false,
            lock_alpha: false, screen_rot: 0.0, imported: false,
        }
    }
}
impl Brush {
    pub fn grain_mode(&self) -> GrainBlend { self.grain_blend.unwrap_or(if self.grain_multiply { GrainBlend::Multiply } else { GrainBlend::Subtract }) }
    /// Every value within its range, whatever wrote it: older files, other programs, hand edits.
    /// Values that would make a brush paint nothing get the default back.
    pub fn sane(mut self) -> Self {
        let d = Brush::default();
        // Brushes from before velocity-aware smoothing trailed behind the pen and snapped to it in
        // a straight line on release: their smoothing starts again from off.
        if !self.trail_free { (self.smoothing, self.stabilize, self.motion_filter, self.trail_free) = (0.0, 0.0, 0.0, true) }
        let fix = |v: &mut f32, lo: f32, hi: f32, dv: f32| *v = if v.is_finite() { v.clamp(lo, hi) } else { dv };
        // Values that cannot be zero without breaking the brush.
        for (v, dv) in [(&mut self.size, d.size), (&mut self.spacing, d.spacing), (&mut self.opacity, 1.0), (&mut self.flow, 1.0), (&mut self.grain_scale, 1.0), (&mut self.charge, 1.0), (&mut self.attack, 1.0), (&mut self.tip_sharpness, 1.0), (&mut self.max_opacity, 1.0), (&mut self.max_size, d.max_size)] {
            if !v.is_finite() || *v <= 0.0 { *v = dv }
        }
        fix(&mut self.size, 0.5, 2000.0, d.size);
        fix(&mut self.spacing, 0.01, 10.0, d.spacing);
        fix(&mut self.roundness, 0.05, 1.0, 1.0);
        fix(&mut self.angle, -360.0, 360.0, 0.0);
        fix(&mut self.taper, 0.0, 2000.0, 0.0);
        fix(&mut self.taper_end, 0.0, 2000.0, 0.0);
        fix(&mut self.tip_sharpness, 0.2, 5.0, 1.0);
        fix(&mut self.grain_scale, 0.02, 50.0, 1.0);
        fix(&mut self.grain_movement, 0.0, 3.0, d.grain_movement);
        fix(&mut self.grain_streak, 0.0, 1.0, 0.0);
        fix(&mut self.grain_rotation, -360.0, 360.0, 0.0);
        fix(&mut self.grain_contrast, -1.0, 4.0, 0.0);
        fix(&mut self.grain_brightness, -1.0, 1.0, 0.0);
        fix(&mut self.scatter, 0.0, 10.0, 0.0);
        fix(&mut self.min_size, 0.5, 2000.0, d.min_size);
        fix(&mut self.max_size, 0.5, 2000.0, d.max_size);
        fix(&mut self.charge, 0.05, 1.0, 1.0);
        fix(&mut self.attack, 0.05, 1.0, 1.0);
        for (v, dv) in [
            (&mut self.hardness, d.hardness), (&mut self.opacity, 1.0), (&mut self.flow, 1.0), (&mut self.tip_size, d.tip_size), (&mut self.tip_opacity, 1.0),
            (&mut self.grain_depth, 0.0), (&mut self.grain_depth_min, 1.0), (&mut self.min_opacity, 0.0), (&mut self.max_opacity, 1.0),
        ] { fix(v, 0.0, 1.0, dv) }
        for v in [
            &mut self.spacing_jitter, &mut self.falloff, &mut self.count_jitter, &mut self.smoothing, &mut self.stabilize, &mut self.motion_filter, &mut self.motion_expression,
            &mut self.stamp_hardness, &mut self.rot_jitter, &mut self.roundness_jitter, &mut self.size_jitter, &mut self.opacity_jitter, &mut self.wet_edges, &mut self.burnt_edges,
            &mut self.p_size, &mut self.p_opacity, &mut self.p_flow, &mut self.p_bleed, &mut self.p_smoothing, &mut self.v_size, &mut self.v_opacity,
            &mut self.tilt_size, &mut self.tilt_opacity, &mut self.tilt_flow, &mut self.tilt_bleed, &mut self.grain_rot_jitter, &mut self.grain_depth_jitter,
            &mut self.wet, &mut self.dilution, &mut self.grade, &mut self.blur, &mut self.wet_jitter,
            &mut self.hue_jitter, &mut self.sat_jitter, &mut self.light_jitter, &mut self.dark_jitter, &mut self.stroke_hue_jitter, &mut self.stroke_sat_jitter,
            &mut self.stroke_light_jitter, &mut self.stroke_dark_jitter, &mut self.secondary_jitter, &mut self.p_hue, &mut self.p_sat, &mut self.p_light, &mut self.p_secondary,
        ] { fix(v, 0.0, 1.0, 0.0) }
        fix(&mut self.tilt_angle, 0.0, 90.0, 0.0);
        if !self.grain_offset.iter().all(|v| v.is_finite()) { self.grain_offset = [0.0; 2] }
        for c in self.pressure_curve.iter_mut().chain(self.velocity_curve.iter_mut()) { if !c.is_finite() { *c = 0.0 } *c = c.clamp(0.0, 1.0) }
        // A curve stuck at zero would paint nothing with pressure on.
        if self.pressure_curve.iter().all(|c| *c <= 0.0) { self.pressure_curve = LINEAR }
        if self.velocity_curve.iter().all(|c| *c <= 0.0) { self.velocity_curve = LINEAR }
        self.count = self.count.clamp(1, 16);
        (self.min_size, self.max_size) = (self.min_size.min(self.max_size), self.max_size.max(self.min_size));
        (self.min_opacity, self.max_opacity) = (self.min_opacity.min(self.max_opacity), self.max_opacity.max(self.min_opacity));
        // A min/max opacity range above zero, so the brush always lays something.
        if self.max_opacity <= 0.0 { self.max_opacity = 1.0 }
        // Wet brushes need some paint to lay, or a picked-up colour to drag.
        if self.wet > 0.0 && self.dilution >= 1.0 && self.charge <= 0.05 { self.charge = 0.3 }
        if self.name.trim().is_empty() { self.name = "Brush".into() }
        self
    }
    /// Any colour variation: strokes then need a colour per pixel.
    fn colour_varies(&self) -> bool {
        [self.hue_jitter, self.sat_jitter, self.light_jitter, self.dark_jitter, self.secondary_jitter, self.p_hue, self.p_sat, self.p_light, self.p_secondary].iter().any(|v| *v > 0.0)
    }
}

use crate::color_picker::hsv;
fn rgb([h, s, v]: [f32; 3]) -> [f32; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let (c, x) = (v * s, v * s * (1.0 - ((h % 2.0) - 1.0).abs()));
    let m = v - c;
    let (r, g, b) = match h as u32 { 0 => (c, x, 0.0), 1 => (x, c, 0.0), 2 => (0.0, c, x), 3 => (0.0, x, c), 4 => (x, 0.0, c), _ => (c, 0.0, x) };
    [r + m, g + m, b + m]
}

struct Rng(u32);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
    fn sym(&mut self) -> f32 { self.next() * 2.0 - 1.0 }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rect { pub x0: i32, pub y0: i32, pub x1: i32, pub y1: i32 }
impl Rect {
    const EMPTY: Rect = Rect { x0: i32::MAX, y0: i32::MAX, x1: i32::MIN, y1: i32::MIN };
    pub fn is_empty(&self) -> bool { self.x1 <= self.x0 || self.y1 <= self.y0 }
    pub fn union(self, o: Rect) -> Rect {
        Rect { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
}

/// Degrees from upright where the tilt has its full effect.
pub const MOST_TILT: f32 = 60.0;
#[derive(Clone, Copy)]
struct Pt { x: f32, y: f32, p: f32 }
/// One stamp, decided but not laid yet: the end taper needs to know where the stroke stops.
#[derive(Clone, Copy)]
struct Dab { x: f32, y: f32, size: f32, ang: f32, op: f32, flow: f32, round: f32, flip: (bool, bool), p: f32, col: [f32; 3], at: f32,
    /// Grain angle and depth for this stamp, and how wet it is.
    gang: f32, depth: f32, wet: f32,
    /// How much the tilt softens its edge.
    soft: f32,
    /// Direction of the stroke at this stamp.
    dir: f32 }

pub struct Stroke {
    brush: Brush,
    color: [f32; 3],
    alpha: f32,
    w: i32,
    h: i32,
    base: Vec<u8>,
    mask: Vec<f32>,
    /// Colour of each pixel, when stamps differ in colour.
    tint: Vec<[f32; 3]>,
    rng: Rng,
    last: Option<Pt>,
    last_mid: Option<Pt>,
    smooth: Option<Pt>,
    /// The last input sample as it came, before any smoothing.
    raw: Option<Pt>,
    /// Pen speed in px/s, itself smoothed a little.
    pen_speed: f32,
    /// Recent input, for motion filtering.
    recent: Vec<Pt>,
    queue: std::collections::VecDeque<Dab>,
    /// Distance left before the next stamp.
    pending: f32,
    travelled: f32,
    speed: f32,
    dir: f32,
    /// Angle added to every stamp of this stroke.
    start_ang: f32,
    /// Lean of the pen in degrees, along x and y of the drawing; None without a pen that tells it.
    lean: Option<[f32; 2]>,
    reservoir: [f32; 4],
    dirty: Rect,
    /// Texturized grain: where the texture starts for this stroke.
    goff: [f32; 2],
    /// Stamps held for the end taper, shown for now: their region and the coverage under them.
    shown: Option<(Rect, Vec<f32>, Vec<[f32; 3]>)>,
}

impl Stroke {
    /// `base` is the drawing before the stroke (premultiplied RGBA8).
    pub fn new(brush: &Brush, color: [u8; 4], w: u32, h: u32, base: &[u8]) -> Self {
        let wet = brush.wet > 0.0 && brush.blend != Blend::Erase;
        let mut rng = Rng(0x9E37_79B9 ^ (brush.name.len() as u32 + 1));
        let mut c = [color[0] as f32 / 255.0, color[1] as f32 / 255.0, color[2] as f32 / 255.0];
        let b = brush;
        // Stroke colour jitter: one variation for the whole stroke.
        if b.stroke_hue_jitter + b.stroke_sat_jitter + b.stroke_light_jitter + b.stroke_dark_jitter > 0.0 {
            let mut v = hsv(c);
            v[0] += rng.sym() * b.stroke_hue_jitter * 0.5;
            v[1] = (v[1] + rng.sym() * b.stroke_sat_jitter).clamp(0.0, 1.0);
            v[2] = (v[2] + rng.next() * b.stroke_light_jitter - rng.next() * b.stroke_dark_jitter).clamp(0.0, 1.0);
            c = rgb(v);
        }
        let start_ang = if b.random_start { rng.sym() * std::f32::consts::PI } else { 0.0 };
        let goff = if b.grain_auto_offset { [rng.next() * 997.0, rng.next() * 991.0] } else { b.grain_offset };
        let brush = &brush.clone().sane();
        let varies = b.colour_varies() && !wet;
        Self {
            brush: brush.clone(), color: c, alpha: color[3] as f32 / 255.0, w: w as i32, h: h as i32,
            base: if wet { vec![] } else { base.to_vec() },
            mask: if wet { vec![] } else { vec![0.0; (w * h) as usize] },
            tint: if varies { vec![c; (w * h) as usize] } else { vec![] },
            rng, last: None, last_mid: None, smooth: None, raw: None, pen_speed: 0.0, recent: vec![], queue: Default::default(),
            pending: 0.0, travelled: 0.0, speed: 0.0, dir: 0.0, start_ang, lean: None,
            reservoir: [c[0], c[1], c[2], 1.0], dirty: Rect::EMPTY, goff, shown: None,
        }
    }
    fn wet(&self) -> bool { self.mask.is_empty() }
    /// Lean of the pen for the samples to come. Its small tremors are smoothed out.
    pub fn tilt(&mut self, to: Option<[f32; 2]>) {
        self.lean = match (self.lean, to) { (Some(a), Some(b)) => Some([a[0] + (b[0] - a[0]) * 0.4, a[1] + (b[1] - a[1]) * 0.4]), _ => to };
    }
    /// How much the tilt counts: 0 until the brush's angle, 1 at 60 degrees, as far as pens tell.
    fn tilted(&self) -> f32 {
        let from = self.brush.tilt_angle;
        self.lean.map_or(0.0, |l| ((l[0].hypot(l[1]) - from) / (MOST_TILT - from).max(5.0)).clamp(0.0, 1.0))
    }

    /// Feed one input sample; returns the region of `px` that changed.
    pub fn add(&mut self, px: &mut [u8], x: f32, y: f32, pressure: f32, dt: f32) -> Rect {
        let b = &self.brush;
        // Velocity-aware: every smoothing below fades out as the pen speeds up. Slow, careful
        // lines are steadied; quick strokes and sharp turns follow the pen as they are drawn.
        if let Some(r) = self.raw {
            let v = (x - r.x).hypot(y - r.y) / dt.max(0.001);
            self.pen_speed += (v - self.pen_speed) * 0.5;
        }
        self.raw = Some(Pt { x, y, p: pressure });
        let fast = (self.pen_speed / 1500.0).clamp(0.0, 1.0);
        let fast = fast * (2.0 - fast);
        // Motion filtering: the average of the last samples, with some of the movement kept.
        let (mut x, mut y) = (x, y);
        if b.motion_filter > 0.0 {
            let n = 1 + (b.motion_filter * 16.0).round() as usize;
            self.recent.push(Pt { x, y, p: pressure });
            if self.recent.len() > n { let k = self.recent.len() - n; self.recent.drain(..k); }
            let (ax, ay) = self.recent.iter().fold((0.0, 0.0), |a, p| (a.0 + p.x, a.1 + p.y));
            let (ax, ay) = (ax / self.recent.len() as f32, ay / self.recent.len() as f32);
            let e = b.motion_expression.clamp(0.0, 1.0);
            let e = e + (1.0 - e) * fast;
            (x, y) = (ax + (x - ax) * e, ay + (y - ay) * e);
        }
        // Smoothing, then stabilisation (the same pull, scaled by time rather than by sample),
        // both relaxed by speed.
        let k = 1.0 - b.smoothing.clamp(0.0, 0.9) * (1.0 - fast);
        // Stabilisation keeps `s` of the lag per 60th of a second: none at 0, which follows the
        // pen exactly. (This used to read the other way round, so that every brush, even with
        // stabilisation off, trailed far behind the pen and snapped to it on release.)
        let st = b.stabilize.clamp(0.0, 0.9) * (1.0 - fast);
        let k = k * (1.0 - st.powf((dt * 60.0).max(0.1))).clamp(0.1, 1.0);
        // Pressure has its own smoothing, from its own setting only: the position's smoothing
        // and the pen's speed never change how pressure responds.
        let kp = 1.0 - 0.9 * b.p_smoothing.clamp(0.0, 1.0);
        let s = match self.smooth {
            None => Pt { x, y, p: pressure },
            Some(s) => Pt { x: s.x + (x - s.x) * k, y: s.y + (y - s.y) * k, p: s.p + (pressure - s.p) * kp },
        };
        self.smooth = Some(s);
        self.take_back(px);
        self.push(px, s, dt);
        self.show_held(px);
        self.flush(px)
    }

    /// The stamps held back for the end taper (the last `taper_end` pixels of the stroke) are
    /// shown at once, as they would be if the stroke went on, so the line stays under the pen
    /// instead of trailing behind it. They are taken back before the next sample, then laid for
    /// good, tapered if the stroke ends there.
    fn show_held(&mut self, px: &mut [u8]) {
        if self.queue.is_empty() || self.wet() { return }
        let mut r = Rect::EMPTY;
        for d in &self.queue {
            let reach = d.size * 0.75 + 2.0;
            r = r.union(Rect { x0: (d.x - reach).floor() as i32, y0: (d.y - reach).floor() as i32, x1: (d.x + reach).ceil() as i32 + 1, y1: (d.y + reach).ceil() as i32 + 1 });
        }
        let r = Rect { x0: r.x0.max(0), y0: r.y0.max(0), x1: r.x1.min(self.w), y1: r.y1.min(self.h) };
        if r.is_empty() { return }
        let (mut mask, mut tint) = (vec![], vec![]);
        for y in r.y0..r.y1 {
            let (a, b) = ((y * self.w + r.x0) as usize, (y * self.w + r.x1) as usize);
            mask.extend_from_slice(&self.mask[a..b]);
            if !self.tint.is_empty() { tint.extend_from_slice(&self.tint[a..b]) }
        }
        let held: Vec<Dab> = self.queue.iter().copied().collect();
        for d in held { self.dab(px, d) }
        self.shown = Some((r, mask, tint));
    }
    fn take_back(&mut self, px: &mut [u8]) {
        let Some((r, mask, tint)) = self.shown.take() else { return };
        let w = (r.x1 - r.x0) as usize;
        for (row, y) in (r.y0..r.y1).enumerate() {
            let (a, b) = ((y * self.w + r.x0) as usize, (y * self.w + r.x1) as usize);
            self.mask[a..b].copy_from_slice(&mask[row * w..row * w + w]);
            if !self.tint.is_empty() { self.tint[a..b].copy_from_slice(&tint[row * w..row * w + w]) }
            // Where nothing was laid before them, the drawing as it was (the composite skips
            // pixels without coverage).
            for i in a..b { if self.mask[i] <= 0.0 { px[i * 4..i * 4 + 4].copy_from_slice(&self.base[i * 4..i * 4 + 4]) } }
        }
        // Laid again from the coverage as it was, without them.
        self.dirty = self.dirty.union(r);
    }

    /// End the stroke where the pen left, and lay the end taper. The end is reached through the
    /// smoothing filter, a few steps at a time, so it curves in as the pen did: never a straight
    /// segment snapping to the release point. A release reported far from the last sample (a pen
    /// lifting off reports where it hovered) is not followed.
    pub fn finish(&mut self, px: &mut [u8], x: f32, y: f32) -> Rect {
        self.take_back(px);
        if let Some(mut s) = self.smooth {
            let raw = self.raw.unwrap_or(Pt { x, y, p: s.p });
            let reach = (self.brush.size * 0.5).max(3.0);
            let end = if (x - raw.x).hypot(y - raw.y) <= reach { Pt { x, y, p: s.p } } else { Pt { x: raw.x, y: raw.y, p: s.p } };
            // Draining what lag is left in small steps, each joined by the midpoint curve, so the
            // end blends in with the last of the stroke. At speed there is hardly any lag left.
            for _ in 0..12 {
                if (end.x - s.x).hypot(end.y - s.y) < 0.5 { break }
                s = Pt { x: s.x + (end.x - s.x) * 0.5, y: s.y + (end.y - s.y) * 0.5, p: s.p };
                self.push(px, s, 0.016);
            }
            self.push(px, end, 0.016);
            if let Some(m) = self.last_mid { self.segment(px, m, end) }
        }
        let (total, len) = (self.travelled, self.brush.taper_end.max(1e-3));
        while let Some(mut d) = self.queue.pop_front() {
            let t = self.taper_curve((total - d.at) / len);
            d.size *= self.brush.tip_size + (1.0 - self.brush.tip_size) * t;
            d.op *= self.brush.tip_opacity + (1.0 - self.brush.tip_opacity) * t;
            self.dab(px, d);
        }
        self.flush(px)
    }
    fn taper_curve(&self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        let t = if self.brush.taper_classic { t } else { t * t * (3.0 - 2.0 * t) };
        // Sharper tips stay thin for longer.
        if (self.brush.tip_sharpness - 1.0).abs() < 1e-3 { t } else { t.powf(self.brush.tip_sharpness) }
    }

    fn push(&mut self, px: &mut [u8], p: Pt, dt: f32) {
        let Some(l) = self.last else {
            self.last = Some(p);
            self.last_mid = Some(p);
            self.stamp(px, p);
            self.pending = self.step_len(p);
            return;
        };
        let d = (p.x - l.x).hypot(p.y - l.y);
        // 3000 px/s counts as full speed
        let v = (d / dt.max(0.001) / 3000.0).min(1.0);
        self.speed += (v - self.speed) * 0.3;
        let mid = Pt { x: (l.x + p.x) / 2.0, y: (l.y + p.y) / 2.0, p: (l.p + p.p) / 2.0 };
        let a = self.last_mid.unwrap_or(l);
        // Quadratic through the midpoints: input polylines become smooth curves.
        // In steps of a pixel along the curve (up to 128 of them, so that huge, fast strokes stay
        // quick): fast strokes, whose samples are far apart, bend smoothly.
        let n = d.ceil().clamp(1.0, 128.0) as i32;
        let mut prev = a;
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let q = 1.0 - t;
            let f = |a: f32, b: f32, c: f32| q * q * a + 2.0 * q * t * b + t * t * c;
            let cur = Pt { x: f(a.x, l.x, mid.x), y: f(a.y, l.y, mid.y), p: f(a.p, l.p, mid.p) };
            self.segment(px, prev, cur);
            prev = cur;
        }
        self.last = Some(p);
        self.last_mid = Some(mid);
    }

    fn step_len(&mut self, p: Pt) -> f32 {
        let j = if self.brush.spacing_jitter > 0.0 { (1.0 + self.rng.sym() * self.brush.spacing_jitter * 0.9).max(0.1) } else { 1.0 };
        (self.size_at(p) * self.brush.roundness.max(0.1) * self.brush.spacing * j).max(0.5)
    }

    fn segment(&mut self, px: &mut [u8], a: Pt, b: Pt) {
        let d = (b.x - a.x).hypot(b.y - a.y);
        if d < 1e-4 { return }
        self.dir = (b.y - a.y).atan2(b.x - a.x);
        let mut at = self.pending;
        while at <= d {
            let t = at / d;
            let p = Pt { x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t, p: a.p + (b.p - a.p) * t };
            let step = self.step_len(p);
            self.travelled += step;
            self.stamp(px, p);
            at += step;
        }
        self.pending = at - d;
    }

    fn factor(&self, p: Pt, by_pressure: f32, by_speed: f32) -> f32 {
        let pr = respond(&self.brush.pressure_curve, p.p);
        let v = respond(&self.brush.velocity_curve, self.speed);
        (1.0 - by_pressure * (1.0 - pr)) * (1.0 - by_speed * v)
    }
    fn size_at(&self, p: Pt) -> f32 {
        let b = &self.brush;
        let mut s = b.size * self.factor(p, b.p_size, b.v_size);
        if b.taper > 0.0 { s *= b.tip_size + (1.0 - b.tip_size) * self.taper_curve(self.travelled / b.taper) }
        // Up to three times as wide, like the side of a pencil lead.
        s *= 1.0 + 2.0 * b.tilt_size * self.tilted();
        s.clamp(b.min_size.max(0.5), b.max_size.max(b.min_size.max(0.5)))
    }
    /// Colour of one stamp: jitter, pressure and the secondary colour.
    fn stamp_colour(&mut self, p: Pt) -> [f32; 3] {
        let b = &self.brush;
        if !b.colour_varies() { return self.color }
        let light = 1.0 - respond(&b.pressure_curve, p.p);
        let mut v = hsv(self.color);
        v[0] += self.rng.sym() * b.hue_jitter * 0.5 + b.p_hue * light * 0.5;
        v[1] = (v[1] + self.rng.sym() * b.sat_jitter - b.p_sat * light).clamp(0.0, 1.0);
        v[2] = (v[2] + self.rng.next() * b.light_jitter - self.rng.next() * b.dark_jitter + b.p_light * light).clamp(0.0, 1.0);
        let c = rgb(v);
        let k = (self.rng.next() * b.secondary_jitter + b.p_secondary * light).clamp(0.0, 1.0);
        let s = b.secondary.map(|x| x as f32 / 255.0);
        [0, 1, 2].map(|i| c[i] + (s[i] - c[i]) * k)
    }

    fn stamp(&mut self, px: &mut [u8], p: Pt) {
        let b = self.brush.clone();
        let fade = if b.falloff > 0.0 { (1.0 - self.travelled / (150.0 + 3000.0 * (1.0 - b.falloff))).max(0.0) } else { 1.0 };
        if fade <= 0.0 { return }
        let count = b.count.clamp(1, 16);
        let n = (count as f32 - (b.count_jitter * count as f32 * self.rng.next()).round()).max(1.0) as u32;
        let tip = if b.taper > 0.0 { b.tip_opacity + (1.0 - b.tip_opacity) * self.taper_curve(self.travelled / b.taper) } else { 1.0 };
        let leant = self.tilted();
        for _ in 0..n {
            let mut s = self.size_at(p);
            s *= 1.0 - b.size_jitter * self.rng.next();
            let sc = b.scatter * b.size;
            let x = p.x + self.rng.sym() * sc;
            let y = p.y + self.rng.sym() * sc;
            let mut ang = b.angle.to_radians() + self.start_ang + self.rng.sym() * b.rot_jitter * std::f32::consts::PI;
            if b.follow { ang += self.dir }
            if b.oriented { ang += b.screen_rot }
            // Upright, a pen points nowhere.
            if let Some(l) = self.lean.filter(|l| b.tilt_azimuth && l[0].hypot(l[1]) > 3.0) { ang += l[1].atan2(l[0]) }
            let op = self.factor(p, b.p_opacity, b.v_opacity) * (1.0 - b.tilt_opacity * leant) * (1.0 - b.opacity_jitter * self.rng.next()) * fade * tip;
            let flow = b.flow * self.factor(p, b.p_flow, 0.0) * (1.0 - b.tilt_flow * leant);
            let round = b.roundness * (1.0 - b.roundness_jitter * self.rng.next());
            let flip = (b.flip_x && self.rng.next() < 0.5, b.flip_y && self.rng.next() < 0.5);
            let col = self.stamp_colour(p);
            // Random draws only for settings in use, so other brushes keep their exact look.
            let mut jit = |k: f32, sym: bool| if k > 0.0 { k * if sym { self.rng.sym() } else { self.rng.next() } } else { 0.0 };
            let gang = b.grain_rotation.to_radians() + if b.grain_rot_follow { self.dir } else { 0.0 } + jit(b.grain_rot_jitter, true) * std::f32::consts::PI;
            let pr = respond(&b.pressure_curve, p.p);
            let depth = b.grain_depth * (b.grain_depth_min + (1.0 - b.grain_depth_min) * pr) * (1.0 - jit(b.grain_depth_jitter, false));
            let wet = b.wet * (1.0 - jit(b.wet_jitter, false));
            let d = Dab { x, y, size: s.max(0.5), ang, op: op.clamp(0.0, 1.0), flow: flow.clamp(0.0, 1.0), round, flip, p: p.p, col, at: self.travelled, gang, depth, wet, soft: b.tilt_bleed * leant, dir: self.dir };
            if b.taper_end > 0.0 { self.queue.push_back(d) } else { self.dab(px, d) }
        }
        // Stamps far enough from the pen will not be part of the end taper.
        while self.queue.front().is_some_and(|d| d.at < self.travelled - b.taper_end) {
            if let Some(d) = self.queue.pop_front() { self.dab(px, d) }
        }
    }

    fn dab(&mut self, px: &mut [u8], d: Dab) {
        let Dab { x: cx, y: cy, size, ang, op, flow, round, flip, p: pressure, col, gang, depth, wet: pull, soft, dir, at, .. } = d;
        let b = &self.brush;
        let (rx, ry) = (size / 2.0, (size / 2.0 * round.clamp(0.05, 1.0)).max(0.35));
        // Bitmap tips have corners, so their box is the rotated square's.
        let reach = if b.tip.is_some() { rx.hypot(ry) } else { rx.max(ry) } + 1.0;
        let x0 = ((cx - reach).floor() as i32).max(0);
        let y0 = ((cy - reach).floor() as i32).max(0);
        let x1 = ((cx + reach).ceil() as i32 + 1).min(self.w);
        let y1 = ((cy + reach).ceil() as i32 + 1).min(self.h);
        if x0 >= x1 || y0 >= y1 { return }
        self.dirty = self.dirty.union(Rect { x0, y0, x1, y1 });
        let (sn, cs) = ang.sin_cos();
        let tip = b.tip.clone();
        // Improved filtering reads a sharper copy than the stamp's size needs.
        let mip = tip.as_ref().map(|t| t.mip(if b.filter == Filter::Improved { size * 2.0 } else { size }));
        let (nearest, edge) = (b.filter == Filter::None, b.stamp_hardness);
        let aspect = mip.map_or(1.0, |m| m.1 as f32 / m.0 as f32);
        // Keep the long side of a bitmap tip equal to the brush size.
        let (rx, ry) = if aspect <= 1.0 { (rx, ry * aspect) } else { (rx / aspect, ry) };
        let grain = b.grain.clone().filter(|_| depth > 0.0);
        let zoom = if b.grain_follow_size && b.grain_moving { (size / 50.0).max(0.05) } else { 1.0 };
        let (gs, gd, moving) = (1.0 / (b.grain_scale * zoom).max(0.02), depth, b.grain_moving);
        let (gsn, gcs) = gang.sin_cos();
        let (gmode, roll, goff) = (b.grain_mode(), b.grain_movement, self.goff);
        // Moving grain rolls with the pen: a grain fixed to the canvas follows the stamp's centre,
        // one turning with the stroke slides along its own axis by the distance travelled. The
        // slide is never turned by the stroke's direction, whose small wobbles would otherwise
        // throw each stamp onto an unrelated patch, in stripes across the stroke. Streaks stretch
        // the grain along the stroke.
        let (dsn, dcs) = dir.sin_cos();
        let stretch = 1.0 / (1.0 + b.grain_streak * 7.0);
        let (follow, slide, centre) = (b.grain_rot_follow, at * roll, (cx * roll, cy * roll));
        let (contrast, bright) = (b.grain_contrast, b.grain_brightness);
        // Light pressure softens the edge, and so does a leaning pen.
        let hard = (b.hardness * (1.0 - b.p_bleed * (1.0 - respond(&b.pressure_curve, pressure))) * (1.0 - soft)).clamp(0.0, 1.0);
        let aa = 1.0 / rx.min(ry).max(0.5);
        let inner = hard.min(1.0 - aa.min(1.0));
        let wet = self.wet();
        let glaze = b.glaze;
        let (sx, sy) = (if flip.0 { -1.0 } else { 1.0 }, if flip.1 { -1.0 } else { 1.0 });

        if wet {
            // Sample at the leading edge: the centre is already covered by this stroke's own paint.
            let (lx, ly) = (cx + self.dir.cos() * size * 0.5, cy + self.dir.sin() * size * 0.5);
            let r = size * 0.5 * b.blur.clamp(0.0, 1.0);
            let taps: &[(f32, f32)] = if r > 0.5 { &[(0.0, 0.0), (1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] } else { &[(0.0, 0.0)] };
            let (mut picked, mut a) = ([0.0f32; 3], 0.0);
            for (tx, ty) in taps {
                let i = (((ly + ty * r) as i32).clamp(0, self.h - 1) * self.w + ((lx + tx * r) as i32).clamp(0, self.w - 1)) as usize * 4;
                for c in 0..3 { picked[c] += px[i + c] as f32 / 255.0 }
                a += px[i + 3] as f32 / 255.0;
            }
            let a = a / taps.len() as f32;
            let w = pull * a * 0.5;
            let keep = 1.0 - w;
            if a > 0.0 {
                for c in 0..3 { self.reservoir[c] = self.reservoir[c] * keep + picked[c] / taps.len() as f32 / a * w }
            }
            // Slowly refill with the brush colour; diluted brushes carry less of it.
            let pr = respond(&self.brush.pressure_curve, pressure);
            let refill = (1.0 - pull) * (1.0 - self.brush.dilution) * 0.3 * self.brush.charge * (1.0 - self.brush.grade * (1.0 - pr));
            for c in 0..3 { self.reservoir[c] += (col[c] - self.reservoir[c]) * refill.clamp(0.0, 1.0) }
            let load = 1.0 - self.brush.dilution;
            self.reservoir[3] += (load.max(a) - self.reservoir[3]) * 0.3;
        }
        let attack = self.brush.attack;

        for y in y0..y1 {
            for x in x0..x1 {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let (u, v) = ((dx * cs + dy * sn) / rx * sx, (-dx * sn + dy * cs) / ry * sy);
                let mut a = match mip {
                    Some(m) => {
                        if u.abs() > 1.1 || v.abs() > 1.1 { continue }
                        let a = if nearest {
                            let (i, j) = ((((u + 1.0) / 2.0) * m.0 as f32).floor() as i32, (((v + 1.0) / 2.0) * m.1 as f32).floor() as i32);
                            if i < 0 || j < 0 || i >= m.0 as i32 || j >= m.1 as i32 { 0.0 } else { m.2[(j as u32 * m.0 + i as u32) as usize] as f32 / 255.0 }
                        } else { sample(m, (u + 1.0) / 2.0, (v + 1.0) / 2.0) };
                        if edge > 0.0 { ((a - 0.5) * (1.0 + 8.0 * edge) + 0.5).clamp(0.0, 1.0) } else { a }
                    }
                    None => {
                        let r = (u * u + v * v).sqrt();
                        if r >= 1.0 + aa { continue }
                        let t = ((r - inner) / (1.0 + aa * 0.5 - inner)).clamp(0.0, 1.0);
                        let f = 1.0 - t * t * (3.0 - 2.0 * t);
                        // sub-pixel stamps fade instead of disappearing
                        f * (rx * 2.0).min(1.0)
                    }
                };
                if let Some(g) = &grain {
                    // Moving: around the stamp, sliding along by `roll`. Texturized: fixed to the paper.
                    let (gx, gy) = if moving {
                        // Stretched along the stroke, back on the canvas, then turned by the grain's angle.
                        let (along, across) = ((dx * dcs + dy * dsn) * stretch, -dx * dsn + dy * dcs);
                        let (lx, ly) = (along * dcs - across * dsn, along * dsn + across * dcs);
                        let (lx, ly) = if follow { (lx, ly) } else { (lx + centre.0, ly + centre.1) };
                        let (rx, ry) = (lx * gcs + ly * gsn, -lx * gsn + ly * gcs);
                        (((rx + if follow { slide } else { 0.0 }) * gs), ry * gs)
                    }
                        else { let (px_, py_) = (x as f32 + goff[0], y as f32 + goff[1]); ((px_ * gcs + py_ * gsn) * gs, (-px_ * gsn + py_ * gcs) * gs) };
                    let t = g.wrap(gx, gy, gs);
                    let t = ((t - 0.5) * (1.0 + contrast) + 0.5 + bright).clamp(0.0, 1.0);
                    a = gmode.apply(a, t, gd);
                }
                if a <= 0.0 { continue }
                let i = (y * self.w + x) as usize;
                if wet {
                    let k = (a * flow * op * self.brush.opacity * self.reservoir[3] * self.alpha * attack).clamp(0.0, 1.0);
                    let d = &mut px[i * 4..i * 4 + 4];
                    for c in 0..3 { d[c] = to8(d[c] as f32 / 255.0 * (1.0 - k) + self.reservoir[c] * k) }
                    d[3] = to8(d[3] as f32 / 255.0 * (1.0 - k) + k);
                    for c in 0..3 { d[c] = d[c].min(d[3]) }
                } else {
                    let m = &mut self.mask[i];
                    let before = *m;
                    match glaze {
                        // Full flow: coverage is the max of all stamps. Partial flow: stamps build up to `op`.
                        Glaze::Light => { let (cap, k) = if flow >= 1.0 { (op * a, 1.0) } else { (op, a * flow) }; if cap > *m { *m += (cap - *m) * k } }
                        Glaze::Uniform => *m = m.max(op * a * flow),
                        Glaze::Intense => { let k = (a * flow * 1.8).min(1.0); if op > *m { *m += (op - *m) * k } }
                        Glaze::Heavy => *m = m.max(op * a.min(1.0).sqrt()),
                    }
                    // Each pixel takes the colour of the stamps that covered it, by how much they did.
                    if !self.tint.is_empty() && *m > before {
                        let k = (*m - before) / m.max(1e-4);
                        let t = &mut self.tint[i];
                        for c in 0..3 { t[c] += (col[c] - t[c]) * k }
                    }
                }
            }
        }
    }

    fn flush(&mut self, px: &mut [u8]) -> Rect {
        let r = std::mem::replace(&mut self.dirty, Rect::EMPTY);
        if r.is_empty() || self.wet() { return r }
        let b = &self.brush;
        let (we, burnt) = (b.wet_edges, b.burnt_edges);
        let op = b.opacity.clamp(b.min_opacity, b.max_opacity.max(b.min_opacity)) * self.alpha;
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let i = (y * self.w + x) as usize;
                let mut m = self.mask[i];
                if m <= 0.0 { continue }
                // Pigment collects where coverage fades, leaving a lighter interior.
                if we > 0.0 { m = m * (1.0 - we * 0.6 * m) + we * 1.2 * m * (1.0 - m) * 0.8 }
                let mut c = if self.tint.is_empty() { self.color } else { self.tint[i] };
                // Burnt edges: the same rims, darker.
                if burnt > 0.0 { let e = 1.0 - burnt * 4.0 * m * (1.0 - m); c = c.map(|v| v * e) }
                let mut o = if b.luminance && b.blend == Blend::Normal { composite_linear(&self.base[i * 4..i * 4 + 4], c, (m * op).min(1.0)) }
                    else { composite(b.blend, &self.base[i * 4..i * 4 + 4], c, (m * op).min(1.0)) };
                if b.lock_alpha && b.blend != Blend::Erase {
                    // Keep the original coverage: scale the new colour back to it.
                    let (a, bb) = (self.base[i * 4 + 3] as u32, o[3].max(1) as u32);
                    for c in &mut o { *c = (*c as u32 * a / bb).min(255) as u8 }
                }
                px[i * 4..i * 4 + 4].copy_from_slice(&o);
            }
        }
        r
    }
}

fn to8(v: f32) -> u8 { (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8 }

/// Composite a straight colour with coverage `a` over a premultiplied pixel.
/// Normal blending in linear light: mixed colours keep their brightness, as paint does.
fn composite_linear(dst: &[u8], c: [f32; 3], a: f32) -> [u8; 4] {
    let lin = |v: f32| v * v;
    let da = dst[3] as f32 / 255.0;
    let oa = a + da * (1.0 - a);
    if oa <= 0.0 { return [0; 4] }
    let mut out = [0; 4];
    out[3] = to8(oa);
    for i in 0..3 {
        let d = if da > 0.0 { (dst[i] as f32 / 255.0 / da).min(1.0) } else { 0.0 };
        let v = (lin(c[i]) * a + lin(d) * da * (1.0 - a)) / oa;
        out[i] = to8(v.sqrt() * oa).min(out[3]);
    }
    out
}
pub fn composite(mode: Blend, dst: &[u8], c: [f32; 3], a: f32) -> [u8; 4] {
    let da = dst[3] as f32 / 255.0;
    if mode == Blend::Erase {
        let k = 1.0 - a;
        return [to8(dst[0] as f32 / 255.0 * k), to8(dst[1] as f32 / 255.0 * k), to8(dst[2] as f32 / 255.0 * k), to8(da * k)];
    }
    // Behind: the new paint only shows where the old is not, and adds to it.
    let a = if mode == Blend::Behind { a * (1.0 - da) } else { a };
    let oa = if mode == Blend::Behind { da + a } else { a + da * (1.0 - a) };
    let mut out = [0; 4];
    out[3] = to8(oa);
    for i in 0..3 {
        let d = dst[i] as f32 / 255.0;
        let v = if mode == Blend::Behind { d + c[i] * a } else {
            let s = if da > 0.0 { mix(mode, (d / da).min(1.0), c[i]) } else { c[i] };
            // W3C source-over with blending
            a * (1.0 - da) * c[i] + a * da * s + (1.0 - a) * d
        };
        out[i] = to8(v).min(out[3]);
    }
    out
}

fn mix(mode: Blend, b: f32, s: f32) -> f32 {
    match mode {
        Blend::Multiply => b * s,
        Blend::Screen => b + s - b * s,
        Blend::Overlay => if b < 0.5 { 2.0 * b * s } else { 1.0 - 2.0 * (1.0 - b) * (1.0 - s) },
        Blend::Add => (b + s).min(1.0),
        Blend::Darken => b.min(s),
        Blend::Lighten => b.max(s),
        Blend::ColorDodge => if b == 0.0 { 0.0 } else if s >= 1.0 { 1.0 } else { (b / (1.0 - s)).min(1.0) },
        Blend::ColorBurn => if b >= 1.0 { 1.0 } else if s <= 0.0 { 0.0 } else { 1.0 - ((1.0 - b) / s).min(1.0) },
        Blend::SoftLight => {
            if s <= 0.5 { b - (1.0 - 2.0 * s) * b * (1.0 - b) } else {
                let g = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() };
                b + (2.0 * s - 1.0) * (g - b)
            }
        }
        _ => s,
    }
}

/// Stroke thumbnail drawn with the real engine: an S-curve with rising and falling pressure.
/// One stamp of a brush, white on transparent, as it is laid down: tip image or round tip, with
/// its hardness, roundness and angle. Premultiplied RGBA, `n` × `n`.
pub fn stamp_preview(b: &Brush, n: u32) -> Vec<u8> {
    let (r, c) = (n as f32 * 0.42, n as f32 / 2.0);
    let mip = b.tip.as_ref().map(|t| t.mip(r * 2.0));
    let aspect = mip.map_or(1.0, |m| m.1 as f32 / m.0 as f32);
    let (rx, ry) = { let ry = r * b.roundness.clamp(0.05, 1.0); if aspect <= 1.0 { (r, ry * aspect) } else { (r / aspect, ry) } };
    let (sn, cs) = b.angle.to_radians().sin_cos();
    let hard = b.hardness.clamp(0.0, 1.0);
    let mut px = vec![0u8; (n * n * 4) as usize];
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
            let (u, v) = ((dx * cs + dy * sn) / rx, (-dx * sn + dy * cs) / ry);
            let a = match mip {
                Some(m) => if u.abs() > 1.0 || v.abs() > 1.0 { 0.0 } else { sample(m, (u + 1.0) / 2.0, (v + 1.0) / 2.0) },
                None => {
                    let d = (u * u + v * v).sqrt();
                    let t = ((d - hard.min(0.98)) / (1.0 - hard.min(0.98))).clamp(0.0, 1.0);
                    if d >= 1.0 { 0.0 } else { 1.0 - t * t * (3.0 - 2.0 * t) }
                }
            };
            let v = to8(a);
            px[((y * n + x) * 4) as usize..][..4].copy_from_slice(&[v, v, v, v]);
        }
    }
    px
}
/// A grain texture, square, white where it lets paint through.
pub fn grain_preview(g: &Tip, n: u32) -> Vec<u8> {
    let (w, h, d) = &g.mips[0];
    (0..n * n).flat_map(|i| {
        let (x, y) = ((i % n) * *w / n, (i / n) * *h / n);
        let v = d[(y * w + x) as usize];
        [v, v, v, 255]
    }).collect()
}
pub fn preview(brush: &Brush, w: u32, h: u32) -> Vec<u8> {
    let mut b = brush.clone();
    b.size = b.size.clamp(3.0, h as f32 * 0.42);
    b.taper = b.taper.min(w as f32 * 0.3);
    b.smoothing = 0.0;
    // The preview shows the mark itself, on nothing. Erasers, wet paint and blend modes need
    // something underneath to show anything, and a backdrop drawn for them read as a coloured box.
    (b.blend, b.wet, b.dilution) = (Blend::Normal, 0.0, 0.0);
    let mut px = vec![0u8; (w * h * 4) as usize];
    let color = [225, 225, 225, 255];
    let base = px.clone();
    let mut s = Stroke::new(&b, color, w, h, &base);
    let (wf, hf) = (w as f32, h as f32);
    for i in 0..=48 {
        let t = i as f32 / 48.0;
        let x = wf * (0.08 + 0.84 * t);
        let y = hf * (0.5 - 0.22 * (t * std::f32::consts::TAU).sin());
        s.add(&mut px, x, y, (t * std::f32::consts::PI).sin().max(0.05), 0.016);
    }
    s.finish(&mut px, wf * 0.92, hf * 0.5);
    px
}

#[cfg(test)]
mod tests {
    use super::*;
    fn line(b: &Brush, px: &mut [u8], color: [u8; 4]) {
        let base = px.to_vec();
        let mut s = Stroke::new(b, color, 100, 40, &base);
        for i in 0..=20 { s.add(px, 10.0 + i as f32 * 4.0, 20.0, 1.0, 0.016); }
        s.finish(px, 90.0, 20.0);
    }
    fn at(px: &[u8], x: usize, y: usize) -> &[u8] { &px[(y * 100 + x) * 4..][..4] }
    #[test]
    fn solid_stroke_is_opaque_and_bounded() {
        let mut px = vec![0; 16000];
        line(&Brush { smoothing: 0.0, ..Default::default() }, &mut px, [255, 0, 0, 255]);
        assert_eq!(at(&px, 50, 20), [255, 0, 0, 255]);
        assert_eq!(at(&px, 50, 35), [0, 0, 0, 0]);
    }
    #[test]
    fn opacity_caps_overlapping_stamps() {
        let mut px = vec![0; 16000];
        line(&Brush { opacity: 0.5, flow: 0.5, smoothing: 0.0, ..Default::default() }, &mut px, [255, 255, 255, 255]);
        assert!((at(&px, 50, 20)[3] as i32 - 128).abs() < 4, "{:?}", at(&px, 50, 20));
    }
    #[test]
    fn eraser_and_premultiplied_invariant() {
        let mut px = vec![255; 16000];
        line(&Brush { blend: Blend::Erase, hardness: 0.2, ..Default::default() }, &mut px, [0, 0, 0, 255]);
        assert!(at(&px, 50, 20)[3] < 5);
        assert!(px.chunks(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]));
    }
    #[test]
    fn wet_brush_drags_colour() {
        let mut px = vec![0; 16000];
        for p in px.chunks_exact_mut(4).enumerate().filter(|(i, _)| i % 100 < 40).map(|x| x.1) {
            p.copy_from_slice(&[0, 0, 255, 255]);
        }
        line(&Brush { wet: 0.9, smoothing: 0.0, ..Default::default() }, &mut px, [255, 0, 0, 255]);
        assert!(at(&px, 44, 20)[2] > 60, "blue carried past the edge: {:?}", at(&px, 44, 20));
        assert!(px.chunks(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]));
    }
    #[test]
    fn pressure_narrows_stroke() {
        let width = |p: f32| {
            let b = Brush { p_size: 1.0, smoothing: 0.0, ..Default::default() };
            let mut px = vec![0; 16000];
            let base = px.clone();
            let mut s = Stroke::new(&b, [255; 4], 100, 40, &base);
            for i in 0..20 { s.add(&mut px, 10.0 + i as f32 * 4.0, 20.0, p, 0.016); }
            (0..40).filter(|y| at(&px, 50, *y)[3] > 128).count()
        };
        assert!(width(0.4) < width(1.0));
    }
    /// A stroke across a 200 × 60 canvas; coverage per column.
    fn columns(b: &Brush) -> Vec<f32> {
        let (w, h) = (200usize, 60usize);
        let mut px = vec![0; w * h * 4];
        let mut s = Stroke::new(b, [0, 0, 0, 255], w as u32, h as u32, &px.clone());
        for i in 0..=40 { s.add(&mut px, 10.0 + i as f32 * 4.5, 30.0, 1.0, 0.016); }
        s.finish(&mut px, 190.0, 30.0);
        (0..w).map(|x| (0..h).map(|y| px[(y * w + x) * 4 + 3] as f32).sum::<f32>()).collect()
    }
    fn base() -> Brush { Brush { size: 16.0, hardness: 1.0, smoothing: 0.0, spacing: 0.05, ..Default::default() } }
    #[test]
    fn falloff_and_both_tapers_thin_the_stroke() {
        let plain = columns(&base());
        let fall = columns(&Brush { falloff: 0.97, ..base() });
        assert!(fall[180] < plain[180] * 0.6 && (fall[20] - plain[20]).abs() < plain[20] * 0.1, "fades along its length");
        let taper = columns(&Brush { taper: 60.0, taper_end: 60.0, tip_size: 0.1, ..base() });
        assert!(taper[14] < plain[14] * 0.6 && taper[186] < plain[186] * 0.6, "thin at both ends: {} {}", taper[14], taper[186]);
        assert!((taper[100] - plain[100]).abs() < plain[100] * 0.05, "full in the middle");
    }
    #[test]
    fn rendering_modes_differ() {
        let soft = Brush { flow: 0.2, opacity: 1.0, ..base() };
        let sum = |b: &Brush| columns(b).iter().sum::<f32>();
        let (light, heavy, uniform) = (sum(&Brush { glaze: Glaze::Light, ..soft.clone() }), sum(&Brush { glaze: Glaze::Heavy, ..soft.clone() }), sum(&Brush { glaze: Glaze::Uniform, ..soft.clone() }));
        assert!(heavy > light && light > uniform, "{heavy} {light} {uniform}");
    }
    #[test]
    fn colour_jitter_varies_stamps_and_burnt_edges_darken() {
        let (w, h) = (120usize, 40usize);
        let paint = |b: &Brush| {
            let mut px = vec![0; w * h * 4];
            let mut s = Stroke::new(b, [200, 60, 60, 255], w as u32, h as u32, &px.clone());
            for i in 0..=20 { s.add(&mut px, 10.0 + i as f32 * 5.0, 20.0, 1.0, 0.016); }
            s.finish(&mut px, 110.0, 20.0);
            px
        };
        let px = paint(&Brush { hue_jitter: 1.0, spacing: 0.6, ..base() });
        let colours: std::collections::HashSet<_> = px.chunks(4).filter(|p| p[3] == 255).map(|p| (p[0] / 16, p[1] / 16, p[2] / 16)).collect();
        assert!(colours.len() > 3, "{colours:?}");
        let soft = Brush { hardness: 0.0, ..base() };
        let (a, b) = (paint(&soft), paint(&Brush { burnt_edges: 1.0, ..soft.clone() }));
        let i = (14 * w + 60) * 4;
        assert!(b[i] < a[i] && a[i + 3] == b[i + 3], "rims darker, coverage the same: {} {}", a[i], b[i]);
    }
    #[test]
    fn a_tapered_end_does_not_keep_the_line_behind_the_pen() {
        let (w, h) = (200usize, 40usize);
        let b = Brush { taper_end: 40.0, tip_size: 0.2, ..base() };
        let mut px = vec![0; w * h * 4];
        let mut s = Stroke::new(&b, [0, 0, 0, 255], w as u32, h as u32, &px.clone());
        for i in 0..=14 { s.add(&mut px, 10.0 + i as f32 * 10.0, 20.0, 1.0, 0.016); }
        // Inked up to where the pen is now, though the last 40 px may still taper.
        let reach = (0..w).rev().find(|x| px[(20 * w + x) * 4 + 3] > 0).unwrap();
        assert!(reach as f32 > 140.0 - 16.0, "the line reaches {reach}, the pen 150");
        // Released: the end tapers, and nothing is left from the preview.
        s.finish(&mut px, 150.0, 20.0);
        let col = |x: usize| (0..h).filter(|y| px[(y * w + x) * 4 + 3] > 20).count();
        assert!(col(145) < col(60), "tapered: {} against {}", col(145), col(60));
        let mut once = vec![0; w * h * 4];
        let mut t = Stroke::new(&b, [0, 0, 0, 255], w as u32, h as u32, &once.clone());
        for i in 0..=14 { t.add(&mut once, 10.0 + i as f32 * 10.0, 20.0, 1.0, 0.016); }
        t.finish(&mut once, 150.0, 20.0);
        assert!(px == once);
    }
    #[test]
    fn stabilisation_smooths_a_shaky_line() {
        let shaky = |b: &Brush| {
            let (w, h) = (220usize, 80usize);
            let mut px = vec![0; w * h * 4];
            let mut s = Stroke::new(b, [0, 0, 0, 255], w as u32, h as u32, &px.clone());
            // A slow, careful hand: smoothing is for those; quick strokes follow the pen.
            for i in 0..=60 { s.add(&mut px, 10.0 + i as f32 * 3.3, 40.0 + if (i / 4) % 2 == 0 { 8.0 } else { -8.0 }, 1.0, 0.06); }
            s.finish(&mut px, 208.0, 40.0);
            // Away from the ends, where the filter has filled up.
            (0..h).filter(|y| (80..180).any(|x| px[(y * w + x) * 4 + 3] > 0)).count()
        };
        let thin = Brush { size: 3.0, ..base() };
        let (raw, filtered) = (shaky(&thin), shaky(&Brush { motion_filter: 1.0, stabilize: 0.8, ..thin.clone() }));
        assert!(filtered < raw, "{raw} → {filtered}");
    }
    #[test]
    fn quick_turns_and_lifting_the_pen_leave_no_straight_tail() {
        // A quick stroke right, a sharp turn down, and the release.
        let path: Vec<(f32, f32)> = (0..=7).map(|i| (20.0 + i as f32 * 20.0, 30.0)).chain((1..=6).map(|i| (160.0, 30.0 + i as f32 * 20.0))).collect();
        let off = |b: &Brush, release: (f32, f32)| {
            let (w, h) = (200usize, 200usize);
            let mut px = vec![0; w * h * 4];
            let mut s = Stroke::new(b, [0, 0, 0, 255], w as u32, h as u32, &px.clone());
            for p in &path { s.add(&mut px, p.0, p.1, 1.0, 0.016); }
            s.finish(&mut px, release.0, release.1);
            // Ink farther than a brush width from the path drawn.
            let seg = |x: f32, y: f32, a: (f32, f32), b: (f32, f32)| {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let t = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                (x - a.0 - dx * t).hypot(y - a.1 - dy * t)
            };
            let near = |x: f32, y: f32| seg(x, y, (20.0, 30.0), (160.0, 30.0)).min(seg(x, y, (160.0, 30.0), (160.0, 150.0)));
            let bad: Vec<usize> = (0..w * h).filter(|i| px[i * 4 + 3] > 20 && near((i % w) as f32, (i / w) as f32) > b.size).collect();
            bad.len()
        };
        let pen = Brush { size: 6.0, ..base() };
        // Even with every kind of smoothing turned up, a quick stroke keeps to the pen.
        let smoothed = Brush { smoothing: 0.9, stabilize: 0.9, motion_filter: 0.6, ..pen.clone() };
        assert_eq!(off(&pen, (160.0, 150.0)), 0);
        assert!(off(&smoothed, (160.0, 150.0)) < 40, "no chord across the corner: {}", off(&smoothed, (160.0, 150.0)));
        // A pen lifting off reports where it hovered: the stroke does not run there.
        assert_eq!(off(&pen, (40.0, 150.0)), 0, "no line to a far release point");
        // Brushes saved before have their trailing settings cleared, once.
        let old: Brush = serde_json::from_str(&serde_json::to_string(&smoothed).unwrap().replace("\"trail_free\":true", "\"trail_free\":false")).unwrap();
        let old = old.sane();
        assert_eq!((old.smoothing, old.stabilize, old.motion_filter), (0.0, 0.0, 0.0));
        let again = Brush { smoothing: 0.5, ..old }.sane();
        assert_eq!(again.smoothing, 0.5, "smoothing turned on afterwards stays on");
        assert_eq!(Brush::default().smoothing, 0.0);
        assert!(crate::brush_library::defaults().iter().all(|b| b.smoothing == 0.0 && b.stabilize == 0.0), "no preset trails");
    }
    #[test]
    fn every_grain_blend_only_takes_away() {
        for m in GrainBlend::ALL {
            for a in [0.0, 0.3, 1.0] {
                for t in [0.0, 0.5, 1.0] {
                    let v = m.apply(a, t, 1.0);
                    assert!((0.0..=a + 1e-6).contains(&v), "{m:?} {a} {t} → {v}");
                    assert!((m.apply(a, t, 0.0) - a).abs() < 1e-6, "no depth, no change");
                }
            }
        }
        let g = Some(crate::brush_library::paper());
        for m in GrainBlend::ALL {
            for moving in [true, false] {
                let b = Brush { grain: g.clone(), grain_depth: 0.8, grain_blend: Some(m), grain_moving: moving, grain_rot_jitter: 0.5, grain_depth_jitter: 0.3, ..base() };
                let (c, plain) = (columns(&b).iter().sum::<f32>(), columns(&base()).iter().sum::<f32>());
                assert!(c > plain * 0.05 && c < plain, "{m:?} moving {moving}: textured, still painting ({c} of {plain})");
            }
        }
    }
    #[test]
    fn moving_grain_slides_and_streaks_along_the_stroke() {
        // Texture variation along the middle row, for a grain at several movements.
        let row = |b: &Brush| {
            let (w, h) = (200usize, 60usize);
            let mut px = vec![0; w * h * 4];
            let mut s = Stroke::new(b, [0, 0, 0, 255], w as u32, h as u32, &px.clone());
            for i in 0..=40 { s.add(&mut px, 10.0 + i as f32 * 4.5, 30.0, 1.0, 0.016); }
            s.finish(&mut px, 190.0, 30.0);
            (20..180).map(|x| px[(30 * w + x) * 4 + 3] as f32).collect::<Vec<_>>()
        };
        let g = Brush { size: 30.0, grain: Some(crate::brush_library::rough()), grain_depth: 1.0, grain_moving: true, grain_blend: Some(GrainBlend::Multiply), spacing: 0.1, ..base() };
        let changes = |v: &[f32]| v.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>();
        let (still, roll, fast) = (row(&Brush { grain_movement: 0.0, ..g.clone() }), row(&Brush { grain_movement: 1.0, ..g.clone() }), row(&Brush { grain_movement: 3.0, ..g.clone() }));
        assert!(still != roll && roll != fast, "movement changes the texture");
        let streak = row(&Brush { grain_movement: 1.0, grain_streak: 1.0, ..g.clone() });
        assert!(changes(&streak) < changes(&roll) * 0.8, "streaks are smoother along the stroke: {} {}", changes(&streak), changes(&roll));
        assert_eq!(Brush { grain_movement: 9.0, ..Default::default() }.sane().grain_movement, 3.0);
    }
    #[test]
    fn grain_turning_with_a_curving_stroke_has_no_stripes() {
        // A gently curving stroke: grain that jumps from stamp to stamp draws stripes across it,
        // which change much more along the stroke than across it.
        let stripes = |follow: bool| {
            let (w, h) = (420usize, 140usize);
            let mut px = vec![0; w * h * 4];
            let b = Brush { size: 40.0, grain: Some(crate::brush_library::rough()), grain_depth: 1.0, grain_moving: true, grain_movement: 1.0, grain_rot_follow: follow, grain_blend: Some(GrainBlend::Multiply), spacing: 0.05, ..base() };
            let mut s = Stroke::new(&b, [0, 0, 0, 255], w as u32, h as u32, &px.clone());
            let y = |x: f32| 70.0 + (x / 60.0).sin() * 25.0;
            for i in 0..=160 { let x = 20.0 + i as f32 * 2.4; s.add(&mut px, x, y(x), 1.0, 0.016); }
            s.finish(&mut px, 404.0, y(404.0));
            let a = |x: usize, y: usize| px[(y * w + x) * 4 + 3] as f32;
            let (mut along, mut across) = (0.0, 0.0);
            for x in 60..360 {
                let c = y(x as f32) as usize;
                for y in c - 8..c + 8 { along += (a(x + 1, y) - a(x, y)).abs(); across += (a(x, y + 1) - a(x, y)).abs() }
            }
            along / across
        };
        let (still, turning) = (stripes(false), stripes(true));
        assert!(turning < 1.2 && still < 1.2, "the grain is even both ways: {still} {turning}");
    }
    #[test]
    fn broken_or_older_brushes_are_repaired() {
        // Zeros where zero means nothing at all, and values out of range.
        let b: Brush = serde_json::from_str(r#"{"name":"","size":0,"opacity":0,"flow":0,"spacing":0,"grain_scale":0,"charge":0,"count":0,"max_opacity":0,"min_size":900,"max_size":10,"pressure_curve":[0,0,0,0,0],"hardness":7}"#).unwrap();
        let b = b.sane();
        assert!(b.size > 0.0 && b.opacity == 1.0 && b.flow == 1.0 && b.spacing > 0.0 && b.grain_scale > 0.0 && b.count == 1 && b.max_opacity == 1.0 && b.hardness == 1.0);
        assert!(b.min_size <= b.max_size && b.pressure_curve == LINEAR && b.name == "Brush");
        assert!(columns(&b)[100] > 0.0, "and it paints");
        // A brush saved before grain blend modes: its old switch decides.
        let old: Brush = serde_json::from_str(r#"{"name":"x","grain_multiply":true}"#).unwrap();
        assert_eq!(old.grain_mode(), GrainBlend::Multiply);
        assert_eq!(Brush::default().grain_mode(), GrainBlend::Subtract);
    }
    #[test]
    fn filters_sharpness_and_luminance() {
        let tip = Some(Arc::new(Tip::new(8, 8, (0..64).map(|i| if (i % 8) > 3 { 255 } else { 40 }).collect()).unwrap()));
        let sum = |b: &Brush| columns(b).iter().sum::<f32>();
        let classic = sum(&Brush { tip: tip.clone(), size: 30.0, ..base() });
        let nearest = sum(&Brush { tip: tip.clone(), size: 30.0, filter: Filter::None, ..base() });
        let hard = sum(&Brush { tip: tip.clone(), size: 30.0, stamp_hardness: 1.0, ..base() });
        assert!((classic - nearest).abs() > 1.0 && (classic - hard).abs() > 1.0, "{classic} {nearest} {hard}");
        let t = |s: f32| columns(&Brush { taper: 80.0, tip_size: 0.0, tip_sharpness: s, ..base() })[30];
        assert!(t(3.0) < t(1.0), "a sharper tip is thinner near the start");
        // Red over green: brighter in linear light than on screen values.
        let mid = |lum: bool| composite_linear(&[0, 255, 0, 255], [1.0, 0.0, 0.0], 0.5)[1] as i32 * lum as i32 + composite(Blend::Normal, &[0, 255, 0, 255], [1.0, 0.0, 0.0], 0.5)[1] as i32 * (!lum) as i32;
        assert!(mid(true) > mid(false));
    }
}

//! Non-destructive per-channel curve modifiers.
use crate::curve::Channel;
use crate::icon_data as ic;
use crate::icons;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Wave { Sine, Cosine, Triangle, Square }

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum ModKind {
    Noise { strength: f32, scale: f32, phase: f32, offset: f32 },
    Limits { min_x: Option<f32>, max_x: Option<f32>, min_y: Option<f32>, max_y: Option<f32> },
    Function { wave: Wave, amplitude: f32, frequency: f32, phase: f32, offset: f32, additive: bool },
    Smooth { iterations: u32 },
    Cycles { before: u32, after: u32, mirror: bool, with_offset: bool },
}

impl ModKind {
    pub fn name(&self) -> &'static str {
        match self {
            ModKind::Noise { .. } => "Noise",
            ModKind::Limits { .. } => "Limits",
            ModKind::Function { .. } => "Built-in Function",
            ModKind::Smooth { .. } => "Smooth",
            ModKind::Cycles { .. } => "Cycles",
        }
    }
    pub fn icon(&self) -> &'static icons::Icon {
        match self {
            ModKind::Noise { .. } => &ic::MOD_NOISE,
            ModKind::Limits { .. } => &ic::MOD_ENVELOPE,
            ModKind::Function { .. } => &ic::MOD_WAVE,
            ModKind::Smooth { .. } => &ic::MOD_SMOOTH,
            ModKind::Cycles { .. } => &ic::MOD_ARRAY,
        }
    }
    pub fn defaults() -> [ModKind; 5] {
        [
            ModKind::Noise { strength: 20.0, scale: 5.0, phase: 0.0, offset: 0.0 },
            ModKind::Limits { min_x: None, max_x: None, min_y: None, max_y: None },
            ModKind::Function { wave: Wave::Sine, amplitude: 20.0, frequency: 1.0, phase: 0.0, offset: 0.0, additive: true },
            ModKind::Smooth { iterations: 4 },
            ModKind::Cycles { before: 0, after: 0, mirror: false, with_offset: false },
        ]
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Modifier {
    /// Which one it is, for the panel: what is selected or folded follows it through a move or an
    /// undo. Neither saved nor compared.
    #[serde(skip, default = "fresh")]
    pub uid: u64,
    pub kind: ModKind,
    pub enabled: bool,
    pub influence: f32,
    /// The frames it acts on; everywhere without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<Range>,
}
fn fresh() -> u64 { static NEXT: AtomicU64 = AtomicU64::new(1); NEXT.fetch_add(1, Ordering::Relaxed) }
impl PartialEq for Modifier {
    fn eq(&self, o: &Self) -> bool { (&self.kind, self.enabled, self.influence, self.range) == (&o.kind, o.enabled, o.influence, o.range) }
}
impl Modifier {
    pub fn new(kind: ModKind) -> Self { Self { uid: fresh(), kind, enabled: true, influence: 1.0, range: None } }
    /// The same settings, as a modifier of its own.
    pub fn copy(&self) -> Self { Self { uid: fresh(), ..self.clone() } }
    /// How much of the modifier shows at `t`, from 0 to 1.
    fn weight(&self, t: f32) -> f32 { self.influence * self.range.map_or(1.0, |r| r.weight(t)) }
}
/// Frames from `start` to `end`, both included and counted from 0. The modifier comes in over
/// `fade_in` frames after the start and goes out over `fade_out` frames before the end.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Range { pub start: f32, pub end: f32, pub fade_in: f32, pub fade_out: f32 }
impl Range {
    pub fn new(a: usize, b: usize) -> Self { Range { start: a.min(b) as f32, end: a.max(b) as f32, fade_in: 0.0, fade_out: 0.0 } }
    fn weight(&self, t: f32) -> f32 {
        if t < self.start || t > self.end { return 0.0 }
        let up = if self.fade_in > 0.0 { (t - self.start) / self.fade_in } else { 1.0 };
        let down = if self.fade_out > 0.0 { (self.end - t) / self.fade_out } else { 1.0 };
        up.min(down).clamp(0.0, 1.0)
    }
}

impl Channel {
    /// Final value: keyframes, then the modifier stack, clamped to the parameter's range.
    pub fn eval(&self, t: f32) -> f32 { self.eval_upto(self.modifiers.len(), self.stepped(t)).clamp(self.min, self.max) }
    /// The frame whose value shows at `t`: with a step of n, the value is held n frames.
    pub fn stepped(&self, t: f32) -> f32 {
        if self.step >= 1.0 { ((t + 1e-4) / self.step).floor() * self.step } else { t }
    }

    /// Each modifier samples the curve produced by everything below it, so time- and
    /// value-modifiers compose in any order without baking anything.
    fn eval_upto(&self, n: usize, t: f32) -> f32 {
        if n == 0 { return self.base(t) }
        let m = &self.modifiers[n - 1];
        let below = |t: f32| self.eval_upto(n - 1, t);
        let weight = m.weight(t);
        if !m.enabled || weight <= 0.0 { return below(t) }
        let out = match &m.kind {
            ModKind::Noise { strength, scale, phase, offset } => {
                below(t) + strength * fractal_noise((t - offset) / scale.max(0.01) + phase * 17.31)
            }
            ModKind::Limits { min_x, max_x, min_y, max_y } => {
                let mut x = t;
                if let Some(v) = min_x { x = x.max(*v) }
                if let Some(v) = max_x { x = x.min(*v) }
                let mut y = below(x);
                if let Some(v) = min_y { y = y.max(*v) }
                if let Some(v) = max_y { y = y.min(*v) }
                y
            }
            ModKind::Function { wave, amplitude, frequency, phase, offset, additive } => {
                // frequency: cycles per 24 frames; phase: cycles
                let u = t * frequency / 24.0 + phase;
                let tau = std::f32::consts::TAU;
                let w = match wave {
                    Wave::Sine => (u * tau).sin(),
                    Wave::Cosine => (u * tau).cos(),
                    Wave::Triangle => 1.0 - 4.0 * ((u + 0.25).rem_euclid(1.0) - 0.5).abs(),
                    Wave::Square => if u.rem_euclid(1.0) < 0.5 { 1.0 } else { -1.0 },
                };
                w * amplitude + offset + if *additive { below(t) } else { 0.0 }
            }
            ModKind::Smooth { iterations } => {
                // N passes of a [1 2 1]/4 kernel equal one binomial(2N) kernel.
                let n = (*iterations).min(12) as i32;
                let (mut sum, mut w, mut c) = (0.0, 0.0, 1.0f32);
                for k in 0..=2 * n {
                    sum += c * below(t + (k - n) as f32);
                    w += c;
                    c = c * (2 * n - k) as f32 / (k + 1) as f32;
                }
                sum / w
            }
            ModKind::Cycles { before, after, mirror, with_offset } => match (self.keys.first(), self.keys.last()) {
                (Some(a), Some(b)) if b.frame > a.frame => {
                    let len = b.frame - a.frame;
                    let mut c = ((t - a.frame) / len).floor();
                    // The last key belongs to the first cycle.
                    if t == b.frame { c = 0.0 }
                    if c < 0.0 && *before > 0 { c = c.max(-(*before as f32)) }
                    if c > 0.0 && *after > 0 { c = c.min(*after as f32) }
                    let mut u = (t - a.frame - c * len).clamp(0.0, len);
                    if *mirror && c.rem_euclid(2.0) == 1.0 { u = len - u }
                    let off = if *with_offset && !*mirror { c * (b.value - a.value) } else { 0.0 };
                    below(a.frame + u) + off
                }
                _ => below(t),
            },
        };
        if weight >= 1.0 { out } else { let b = below(t); b + (out - b) * weight }
    }
}

fn hash(i: i32) -> f32 {
    let mut x = (i as u32).wrapping_mul(0x9E37_79B9) ^ 0x5bd1_e995;
    x = (x ^ (x >> 15)).wrapping_mul(0x85eb_ca6b);
    x = (x ^ (x >> 13)).wrapping_mul(0xc2b2_ae35);
    (x ^ (x >> 16)) as f32 / u32::MAX as f32 * 2.0 - 1.0
}
fn fractal_noise(x: f32) -> f32 {
    let one = |x: f32| {
        let i = x.floor();
        let f = x - i;
        let s = f * f * (3.0 - 2.0 * f);
        let (a, b) = (hash(i as i32), hash(i as i32 + 1));
        a + (b - a) * s
    };
    (one(x) + 0.5 * one(x * 2.0 + 31.7) + 0.25 * one(x * 4.0 + 73.1)) / 1.75
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::Interp;
    fn with(k: ModKind) -> Channel {
        let mut c = Channel::new("t", [0; 3], 0.0, -1e6, 1e6);
        c.set_key(0.0, 0.0);
        c.set_key(10.0, 100.0);
        for k in &mut c.keys { k.interp = Interp::Linear }
        c.modifiers.push(Modifier::new(k));
        c
    }
    #[test]
    fn a_range_keeps_the_modifier_to_some_frames() {
        let mut c = with(ModKind::Function { wave: Wave::Sine, amplitude: 0.0, frequency: 0.0, phase: 0.0, offset: 20.0, additive: true });
        let plain = |t: f32| c.base(t);
        let base: Vec<f32> = (0..12).map(|t| plain(t as f32)).collect();
        c.modifiers[0].range = Some(Range::new(6, 3));
        let added = |c: &Channel| (0..12).map(|t| (c.eval(t as f32) - base[t]).round() as i32).collect::<Vec<_>>();
        assert_eq!(added(&c), [0, 0, 0, 20, 20, 20, 20, 0, 0, 0, 0, 0], "both ends included");
        c.modifiers[0].range = Some(Range { fade_in: 2.0, fade_out: 4.0, ..Range::new(2, 10) });
        assert_eq!(added(&c), [0, 0, 0, 10, 20, 20, 20, 15, 10, 5, 0, 0]);
        // Saved with the scene; a scene from before ranges opens, and acts everywhere.
        let m = c.modifiers[0].clone();
        assert_eq!(serde_json::from_str::<Modifier>(&serde_json::to_string(&m).unwrap()).unwrap(), m);
        let old: Modifier = serde_json::from_str(r#"{"kind":{"Smooth":{"iterations":4}},"enabled":true,"influence":1.0}"#).unwrap();
        assert_eq!(old, Modifier::new(ModKind::Smooth { iterations: 4 }));
    }
    #[test]
    fn limits() {
        let c = with(ModKind::Limits { min_x: Some(2.0), max_x: None, min_y: None, max_y: Some(60.0) });
        assert_eq!(c.eval(0.0).round(), 20.0);
        assert_eq!(c.eval(9.0), 60.0);
    }
    #[test]
    fn cycles() {
        let c = with(ModKind::Cycles { before: 0, after: 0, mirror: false, with_offset: true });
        assert!((c.eval(25.0) - 250.0).abs() < 0.01);
        assert!((c.eval(-5.0) + 50.0).abs() < 0.01);
        let c = with(ModKind::Cycles { before: 0, after: 0, mirror: true, with_offset: false });
        assert!((c.eval(12.0) - 80.0).abs() < 0.01);
        let c = with(ModKind::Cycles { before: 0, after: 1, mirror: false, with_offset: false });
        assert!((c.eval(15.0) - 50.0).abs() < 0.01);
        assert!((c.eval(99.0) - 100.0).abs() < 0.01);
    }
    #[test]
    fn functions_noise_smooth() {
        let f = |wave| with(ModKind::Function { wave, amplitude: 7.0, frequency: 1.0, phase: 0.0, offset: 0.0, additive: false });
        assert!((f(Wave::Sine).eval(6.0) - 7.0).abs() < 1e-3);
        assert!((f(Wave::Cosine).eval(0.0) - 7.0).abs() < 1e-3);
        assert!((f(Wave::Triangle).eval(6.0) - 7.0).abs() < 1e-3);
        assert_eq!(f(Wave::Square).eval(18.0), -7.0);
        let n = with(ModKind::Noise { strength: 10.0, scale: 3.0, phase: 0.0, offset: 0.0 });
        let keys = n.keys.clone();
        assert!((0..40).all(|i| (n.eval(i as f32) - n.base(i as f32)).abs() <= 10.01));
        assert_eq!(n.keys, keys);
        let s = with(ModKind::Smooth { iterations: 4 });
        assert!((s.eval(5.0) - 50.0).abs() < 0.1);
        assert!(s.eval(0.0) > 1.0);
    }
}

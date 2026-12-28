//! Animation channels: keyframes, interpolation and Bezier handles.
use crate::modifiers::Modifier;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Interp { Constant, Linear, Bezier, Sine, Cubic, Expo, Back, Bounce, Elastic }
impl Interp {
    pub const ALL: [Interp; 9] = [
        Interp::Constant, Interp::Linear, Interp::Bezier, Interp::Sine, Interp::Cubic,
        Interp::Expo, Interp::Back, Interp::Bounce, Interp::Elastic,
    ];
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Easing { In, Out, InOut }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Handle { Aligned, Free, Vector, AutoClamped }
impl Handle {
    pub const ALL: [Handle; 4] = [Handle::Aligned, Handle::Free, Handle::Vector, Handle::AutoClamped];
    fn auto(self) -> bool { matches!(self, Handle::Vector | Handle::AutoClamped) }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Extrapolate { Constant, Linear }

/// Handles are stored as offsets from the key: (frames, value).
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Key {
    pub id: u32,
    pub frame: f32,
    pub value: f32,
    pub interp: Interp,
    pub easing: Easing,
    pub lt: Handle,
    pub rt: Handle,
    pub l: (f32, f32),
    pub r: (f32, f32),
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Channel {
    pub name: String,
    pub color: [u8; 3],
    pub visible: bool,
    pub locked: bool,
    pub default: f32,
    pub min: f32,
    pub max: f32,
    pub keys: Vec<Key>,
    pub modifiers: Vec<Modifier>,
    pub extrapolate: Extrapolate,
    /// Stepped evaluation: 0 continuous; n ≥ 1 holds each value for n frames, like animation on
    /// ones, twos, threes.
    #[serde(default)]
    pub step: f32,
    /// The style and the part of its colour (red, green, blue, opacity) this curve drives.
    #[serde(default)]
    pub style: Option<(u16, u8)>,
    /// A value tried at one frame of an animated curve, without a key: it goes with the frame.
    #[serde(skip)]
    pub held: Option<(f32, f32)>,
    next_id: u32,
}

impl Channel {
    pub fn new(name: &str, color: [u8; 3], default: f32, min: f32, max: f32) -> Self {
        Self {
            name: name.into(), color, visible: true, locked: false, default, min, max,
            keys: vec![], modifiers: vec![], extrapolate: Extrapolate::Constant, step: 0.0, style: None, held: None, next_id: 1,
        }
    }

    pub fn animated(&self) -> bool { !self.keys.is_empty() || !self.modifiers.is_empty() }

    /// Curve value from keyframes only. `eval` (modifiers.rs) adds the stack.
    pub fn base(&self, t: f32) -> f32 {
        let (Some(first), Some(last)) = (self.keys.first(), self.keys.last()) else { return self.default };
        // A stepped curve reads the first frame of the step, whose value shows here.
        if let Some((_, v)) = self.held.filter(|h| t > self.stepped(h.0) - 0.01 && t < h.0 + 0.01) { return v }
        let lin = self.extrapolate == Extrapolate::Linear && self.keys.len() > 1;
        if t <= first.frame {
            if !lin { return first.value }
            let n = &self.keys[1];
            let s = match first.interp {
                Interp::Bezier => slope(first.r),
                Interp::Constant => 0.0,
                _ => slope((n.frame - first.frame, n.value - first.value)),
            };
            return first.value + s * (t - first.frame);
        }
        if t >= last.frame {
            if !lin { return last.value }
            let p = &self.keys[self.keys.len() - 2];
            let s = match p.interp {
                Interp::Bezier => slope(last.l),
                Interp::Constant => 0.0,
                _ => slope((last.frame - p.frame, last.value - p.value)),
            };
            return last.value + s * (t - last.frame);
        }
        let i = self.keys.partition_point(|k| k.frame <= t) - 1;
        let (a, b) = (&self.keys[i], &self.keys[i + 1]);
        let d = b.frame - a.frame;
        match a.interp {
            Interp::Constant => a.value,
            Interp::Bezier => {
                let (mut r, mut l) = (a.r, b.l);
                r.0 = r.0.max(0.0);
                l.0 = l.0.min(0.0);
                // Shorten handles that would make the curve fold back in time.
                let total = r.0 - l.0;
                if total > d {
                    let f = d / total;
                    r = (r.0 * f, r.1 * f);
                    l = (l.0 * f, l.1 * f);
                }
                let bez = |p0: f32, p1: f32, p2: f32, p3: f32, s: f32| {
                    let q = 1.0 - s;
                    q * q * q * p0 + 3.0 * q * q * s * p1 + 3.0 * q * s * s * p2 + s * s * s * p3
                };
                let x = t - a.frame;
                let (mut lo, mut hi) = (0.0f32, 1.0f32);
                for _ in 0..24 {
                    let m = (lo + hi) * 0.5;
                    if bez(0.0, r.0, d + l.0, d, m) < x { lo = m } else { hi = m }
                }
                bez(a.value, a.value + r.1, b.value + l.1, b.value, (lo + hi) * 0.5)
            }
            kind => a.value + (b.value - a.value) * ease(kind, a.easing, (t - a.frame) / d),
        }
    }

    fn fresh_id(&mut self) -> u32 { self.next_id += 1; self.next_id }

    /// Insert a key, or change the value of the one already at that frame. Returns its id.
    pub fn set_key(&mut self, frame: f32, value: f32) -> u32 {
        if let Some(k) = self.keys.iter_mut().find(|k| (k.frame - frame).abs() < 0.01) {
            k.value = value;
            let id = k.id;
            self.refresh();
            return id;
        }
        let interp = self.keys.iter().rev().find(|k| k.frame < frame).map_or(Interp::Bezier, |k| k.interp);
        let id = self.fresh_id();
        self.keys.push(Key {
            id, frame, value, interp, easing: Easing::InOut,
            lt: Handle::AutoClamped, rt: Handle::AutoClamped, l: (-1.0, 0.0), r: (1.0, 0.0),
        });
        self.refresh();
        id
    }

    /// Set the value at a frame the way an editor does. With automatic keys, it is keyed. Without,
    /// no key is ever added: the constant changes, or the key already there, or the value is only
    /// held until the frame changes.
    pub fn put(&mut self, frame: f32, value: f32, autokey: bool) {
        if self.locked { return }
        let value = value.clamp(self.min, self.max);
        if autokey { self.set_key(frame, value); }
        else if let Some(at) = self.key_at(frame).map(|k| k.frame) { self.set_key(at, value); }
        else if self.keys.is_empty() { self.default = value }
        else { self.held = Some((frame, value)) }
    }
    /// Move the value at a frame by `d`, to make up for a change elsewhere (a parent, a pivot).
    /// Without automatic keys the whole curve moves.
    pub fn nudge(&mut self, frame: f32, d: f32, autokey: bool) {
        if self.locked || d == 0.0 { return }
        if autokey || self.keys.is_empty() { let v = self.base(frame) + d; self.put(frame, v, autokey && !self.keys.is_empty()); return }
        for k in &mut self.keys { k.value = (k.value + d).clamp(self.min, self.max) }
        let held = self.held.map(|h| (h.0, (h.1 + d).clamp(self.min, self.max)));
        self.refresh();
        self.held = held;
    }
    pub fn key_here(&mut self, frame: f32) { if !self.locked { let v = self.base(frame); self.set_key(frame, v); } }
    pub fn unkey(&mut self, frame: f32) { self.keys.retain(|k| (k.frame - frame).abs() >= 0.5); self.refresh() }
    /// One value for the whole shot again: the one at this frame.
    pub fn still(&mut self, frame: f32) { self.default = self.base(frame); self.keys.clear(); self.refresh() }

    /// Paste a full key; an existing key on the same frame is replaced.
    pub fn insert(&mut self, mut k: Key) -> u32 {
        self.keys.retain(|o| (o.frame - k.frame).abs() >= 0.01);
        k.id = self.fresh_id();
        let id = k.id;
        self.keys.push(k);
        self.refresh();
        id
    }

    pub fn key_at(&self, frame: f32) -> Option<&Key> { self.keys.iter().find(|k| (k.frame - frame).abs() < 0.5) }
    pub fn key_mut(&mut self, id: u32) -> Option<&mut Key> { self.keys.iter_mut().find(|k| k.id == id) }

    /// Sort keys and recompute every automatic handle.
    pub fn refresh(&mut self) {
        self.held = None;
        self.keys.sort_by(|a, b| a.frame.total_cmp(&b.frame));
        let pts: Vec<(f32, f32)> = self.keys.iter().map(|k| (k.frame, k.value)).collect();
        for (i, k) in self.keys.iter_mut().enumerate() {
            let p = i.checked_sub(1).map(|j| pts[j]);
            let x = pts.get(i + 1).copied();
            let dl = p.map_or_else(|| x.map_or(3.0, |x| x.0 - k.frame), |p| k.frame - p.0) / 3.0;
            let dr = x.map_or_else(|| p.map_or(3.0, |p| k.frame - p.0), |x| x.0 - k.frame) / 3.0;
            let s = match (p, x) {
                // flat on extremes and slope-limited, so the curve never overshoots
                (Some(p), Some(x)) if (k.value - p.1) * (x.1 - k.value) > 0.0 => {
                    let s = (x.1 - p.1) / (x.0 - p.0).max(1e-3);
                    let lim = (3.0 * ((k.value - p.1) / (k.frame - p.0).max(1e-3)).abs())
                        .min(3.0 * ((x.1 - k.value) / (x.0 - k.frame).max(1e-3)).abs());
                    s.clamp(-lim, lim)
                }
                _ => 0.0,
            };
            match k.lt {
                Handle::AutoClamped => k.l = (-dl, -s * dl),
                Handle::Vector => k.l = p.map_or((-dl, 0.0), |p| ((p.0 - k.frame) / 3.0, (p.1 - k.value) / 3.0)),
                _ => {}
            }
            match k.rt {
                Handle::AutoClamped => k.r = (dr, s * dr),
                Handle::Vector => k.r = x.map_or((dr, 0.0), |x| ((x.0 - k.frame) / 3.0, (x.1 - k.value) / 3.0)),
                _ => {}
            }
            // An aligned handle opposite an automatic one takes that one's slope.
            if k.lt == Handle::Aligned && k.rt.auto() { k.l = align(k.l, k.r) }
            if k.rt == Handle::Aligned && k.lt.auto() { k.r = align(k.r, k.l) }
        }
    }

    /// Move one handle; aligned partners follow, automatic ones become manual.
    pub fn move_handle(&mut self, id: u32, left: bool, off: (f32, f32)) {
        if let Some(k) = self.key_mut(id) {
            if k.lt == Handle::AutoClamped { k.lt = Handle::Aligned }
            if k.rt == Handle::AutoClamped { k.rt = Handle::Aligned }
            let (this, other) = if left { (&mut k.lt, k.rt) } else { (&mut k.rt, k.lt) };
            if *this == Handle::Vector { *this = Handle::Free }
            let both = *this == Handle::Aligned && other == Handle::Aligned;
            if left {
                k.l = (off.0.min(-0.01), off.1);
                if both { k.r = align(k.r, k.l) }
            } else {
                k.r = (off.0.max(0.01), off.1);
                if both { k.l = align(k.l, k.r) }
            }
        }
        self.refresh();
    }
}

fn ease(kind: Interp, easing: Easing, t: f32) -> f32 {
    fn ease_in(kind: Interp, t: f32) -> f32 {
        match kind {
            Interp::Sine => 1.0 - (t * std::f32::consts::FRAC_PI_2).cos(),
            Interp::Cubic => t * t * t,
            Interp::Expo => if t <= 0.0 { 0.0 } else { 2f32.powf(10.0 * (t - 1.0)) },
            Interp::Back => t * t * (2.70158 * t - 1.70158),
            Interp::Elastic => {
                if t <= 0.0 || t >= 1.0 { return t }
                -(2f32.powf(10.0 * (t - 1.0))) * ((t - 1.075) * std::f32::consts::TAU / 0.3).sin()
            }
            Interp::Bounce => {
                let u = 1.0 - t;
                let (n, d) = (7.5625, 2.75);
                1.0 - if u < 1.0 / d { n * u * u }
                else if u < 2.0 / d { let u = u - 1.5 / d; n * u * u + 0.75 }
                else if u < 2.5 / d { let u = u - 2.25 / d; n * u * u + 0.9375 }
                else { let u = u - 2.625 / d; n * u * u + 0.984375 }
            }
            _ => t,
        }
    }
    match easing {
        Easing::In => ease_in(kind, t),
        Easing::Out => 1.0 - ease_in(kind, 1.0 - t),
        Easing::InOut if t < 0.5 => ease_in(kind, t * 2.0) / 2.0,
        Easing::InOut => 1.0 - ease_in(kind, 2.0 - t * 2.0) / 2.0,
    }
}

fn slope(h: (f32, f32)) -> f32 { if h.0.abs() < 1e-5 { 0.0 } else { h.1 / h.0 } }
/// Keep `h`'s frame extent, give it the slope of `other`.
fn align(h: (f32, f32), other: (f32, f32)) -> (f32, f32) { (h.0, slope(other) * h.0) }

#[cfg(test)]
mod tests {
    use super::*;
    fn ramp() -> Channel {
        let mut c = Channel::new("t", [0; 3], 0.0, -1e6, 1e6);
        c.set_key(0.0, 0.0);
        c.set_key(10.0, 100.0);
        c
    }
    #[test]
    fn interpolation() {
        let mut c = ramp();
        assert!((c.eval(5.0) - 50.0).abs() < 0.1);
        assert!(c.eval(2.0) < 20.0, "auto handles ease in");
        c.keys[0].interp = Interp::Linear;
        assert!((c.eval(2.0) - 20.0).abs() < 0.01);
        c.keys[0].interp = Interp::Constant;
        assert_eq!(c.eval(9.9), 0.0);
        assert_eq!(c.eval(10.0), 100.0);
    }
    #[test]
    fn easings_hit_both_ends() {
        for k in Interp::ALL {
            for e in [Easing::In, Easing::Out, Easing::InOut] {
                if matches!(k, Interp::Constant | Interp::Bezier) { continue }
                assert!(ease(k, e, 0.0).abs() < 0.01, "{k:?} {e:?}");
                assert!((ease(k, e, 1.0) - 1.0).abs() < 0.01, "{k:?} {e:?}");
            }
        }
    }
    #[test]
    fn vector_handles_are_straight() {
        let mut c = ramp();
        for k in &mut c.keys { k.lt = Handle::Vector; k.rt = Handle::Vector }
        c.refresh();
        assert!((c.eval(3.0) - 30.0).abs() < 0.1);
    }
    #[test]
    fn auto_clamped_never_overshoots() {
        let mut c = ramp();
        c.set_key(11.0, 101.0);
        c.set_key(30.0, 0.0);
        for i in 0..300 {
            let v = c.eval(i as f32 / 10.0);
            assert!((-0.01..=101.01).contains(&v), "{v}");
        }
    }
    #[test]
    fn aligned_pair_follows_free_does_not() {
        let mut c = ramp();
        let id = c.set_key(5.0, 50.0);
        c.move_handle(id, false, (1.0, 10.0));
        let l = c.keys[1].l;
        assert!((l.1 / l.0 - 10.0).abs() < 0.01);
        c.keys[1].lt = Handle::Free;
        c.keys[1].rt = Handle::Free;
        c.move_handle(id, false, (1.0, -5.0));
        assert_eq!(c.keys[1].l, l);
    }
}

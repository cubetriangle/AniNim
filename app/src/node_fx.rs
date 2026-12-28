//! FX node graph: data, timeline synchronisation and CPU evaluation.
//!
//! The graph is the only source of truth. A layer's blend mode and FX badges are *read from* it
//! (`chain`), so the timeline and the node editor cannot drift apart.
use crate::color_picker::{from_hsv, hsv};
use crate::curve::Channel;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tiny_skia::{BlendMode, FilterQuality, Pixmap, PixmapPaint, Transform};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sock { Image, Mask, Value }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Kind {
    Layer, Solid, Value, Time, MathAdd, MathMul, NoiseTex,
    Hsv, Balance, BrightContrast, Invert, Levels, Tint, Posterize,
    Gaussian, Directional, Glow, Sharpen,
    Chromatic, Wave, Pixelate, Turbulence,
    SetAlpha, MaskInvert, LumaKey, ChromaKey, Outline, Shadow,
    Transform, Flip,
    Merge, Blend, MaskMix, Output, Group,
    /// An effect from an addon.
    Addon(crate::addons::AddonId),
}
use Kind::*;

pub struct Spec {
    pub name: &'static str,
    pub cat: &'static str,
    pub inputs: &'static [(&'static str, Sock)],
    pub outputs: &'static [(&'static str, Sock)],
    /// name, default, min, max
    pub params: &'static [(&'static str, f32, f32, f32)],
}

pub const CATEGORIES: [&str; 8] =
    ["Input", "Color", "Blur & Glow", "Distort", "Matte / Mask", "Transform", "Composite / Output", "Addons"];
/// The app's nodes, then those of the addons in use.
pub fn all() -> Vec<Kind> { ALL.into_iter().chain(crate::addons::effects().into_iter().map(Addon)).collect() }
pub const ALL: [Kind; 34] = [
    Layer, Solid, Value, Time, MathAdd, MathMul, NoiseTex, Hsv, Balance, BrightContrast, Invert, Levels, Tint, Posterize,
    Gaussian, Directional, Glow, Sharpen, Chromatic, Wave, Pixelate, Turbulence, SetAlpha, MaskInvert, LumaKey, ChromaKey,
    Outline, Shadow, Kind::Transform, Flip, Merge, Blend, MaskMix, Output,
];
pub const QUICK: [Kind; 7] = [Gaussian, Glow, Shadow, Hsv, Balance, Chromatic, Outline];

impl Kind {
    pub fn icon(self) -> &'static crate::icons::Icon {
        use crate::icon_data as ic;
        match self {
            Layer => &ic::RENDERLAYERS, Solid => &ic::COLOR, Value => &ic::DECORATE_DRIVER, Time => &ic::TIME, MathAdd => &ic::ADD, MathMul => &ic::X,
            NoiseTex => &ic::TEXTURE, Hsv => &ic::MOD_HUE_SATURATION, Balance => &ic::MOD_COLOR_BALANCE, BrightContrast => &ic::MOD_BRIGHTNESS_CONTRAST,
            Invert => &ic::IMAGE_ALPHA, Levels => &ic::IPO_LINEAR, Tint => &ic::MOD_TINT, Posterize => &ic::IPO_CONSTANT, Gaussian => &ic::MOD_SMOOTH,
            Directional => &ic::CON_LOCLIKE, Glow => &ic::LIGHT, Sharpen => &ic::SHARPCURVE, Chromatic => &ic::IMAGE_RGB, Wave => &ic::MOD_WAVE,
            Pixelate => &ic::GRID, Turbulence => &ic::MOD_NOISE, SetAlpha => &ic::MOD_OPACITY, MaskInvert => &ic::MOD_MASK, LumaKey => &ic::IMAGE_ALPHA,
            ChromaKey => &ic::EYEDROPPER, Outline => &ic::MOD_OUTLINE, Shadow => &ic::GHOST_ENABLED, Kind::Transform => &ic::CON_TRANSFORM, Flip => &ic::MOD_MIRROR,
            Group => &ic::FILE_FOLDER, Merge => &ic::RENDERLAYERS, Blend => &ic::OVERLAY, MaskMix => &ic::MOD_MASK, Output => &ic::OUTPUT, Addon(_) => &ic::NODE,
        }
    }
    /// What to know about an addon effect: what is wrong with it (true), or what it does.
    pub fn note(self) -> Option<(bool, String)> {
        let Addon(a) = self else { return None };
        let Some(d) = a.def() else { return Some((true, format!("The addon {} is not installed, or is turned off (Addons > Manage addons). The picture goes through unchanged.", a.key().split('/').next().unwrap_or("?")))) };
        if let Some(f) = a.failed() { return Some((true, format!("The graphics card refused this effect: {f}"))) }
        if !crate::gpu_fx::card() { return Some((true, "Addon effects need a graphics card. The picture goes through unchanged.".into())) }
        (!d.hint.is_empty()).then(|| (false, d.hint.clone()))
    }
    pub fn spec(self) -> Spec {
        const FILTER: &[(&str, Sock)] = &[("Image", Sock::Image), ("Mask", Sock::Mask)];
        const IMG: &[(&str, Sock)] = &[("Image", Sock::Image)];
        const VAL: &[(&str, Sock)] = &[("Value", Sock::Value)];
        const IM: &[(&str, Sock)] = &[("Image", Sock::Image), ("Alpha", Sock::Mask)];
        let s = |name, cat: usize, inputs, outputs, params| Spec { name, cat: CATEGORIES[cat], inputs, outputs, params };
        match self {
            Layer => s("Layer", 0, &[], IM, &[]),
            Group => s("Group", 0, IMG, IMG, &[]),
            Solid => s("Solid Color", 0, &[], IM, &[("Red", 1.0, 0.0, 1.0), ("Green", 1.0, 0.0, 1.0), ("Blue", 1.0, 0.0, 1.0), ("Alpha", 1.0, 0.0, 1.0)]),
            Value => s("Value", 0, &[], VAL, &[("Value", 0.0, -1e5, 1e5)]),
            Time => s("Time", 0, &[], VAL, &[("Scale", 1.0, -1000.0, 1000.0), ("Offset", 0.0, -1e5, 1e5)]),
            MathAdd => s("Math: Add", 0, &[], VAL, &[("A", 0.0, -1e5, 1e5), ("B", 0.0, -1e5, 1e5)]),
            MathMul => s("Math: Multiply", 0, &[], VAL, &[("A", 1.0, -1e5, 1e5), ("B", 1.0, -1e5, 1e5)]),
            NoiseTex => s("Noise Texture", 0, &[], IM, &[("Scale", 60.0, 1.0, 2000.0), ("Seed", 0.0, 0.0, 1000.0), ("Contrast", 1.5, 0.0, 10.0)]),
            Hsv => s("HSV", 1, FILTER, IMG, &[("Hue", 0.0, -180.0, 180.0), ("Saturation", 100.0, 0.0, 300.0), ("Value", 100.0, 0.0, 300.0)]),
            Balance => s("Color Balance", 1, FILTER, IMG, &[("Red", 0.0, -100.0, 100.0), ("Green", 0.0, -100.0, 100.0), ("Blue", 0.0, -100.0, 100.0)]),
            BrightContrast => s("Brightness / Contrast", 1, FILTER, IMG, &[("Brightness", 0.0, -100.0, 100.0), ("Contrast", 0.0, -100.0, 100.0)]),
            Invert => s("Invert", 1, FILTER, IMG, &[("Amount", 100.0, 0.0, 100.0)]),
            Levels => s("Levels", 1, FILTER, IMG, &[("Black", 0.0, 0.0, 1.0), ("White", 1.0, 0.0, 1.0), ("Gamma", 1.0, 0.05, 10.0)]),
            Tint => s("Tint", 1, FILTER, IMG, &[("Red", 1.0, 0.0, 1.0), ("Green", 0.5, 0.0, 1.0), ("Blue", 0.2, 0.0, 1.0), ("Amount", 100.0, 0.0, 100.0)]),
            Posterize => s("Posterize", 1, FILTER, IMG, &[("Levels", 4.0, 2.0, 64.0)]),
            Gaussian => s("Gaussian Blur", 2, FILTER, IMG, &[("Radius", 10.0, 0.0, 300.0)]),
            Directional => s("Directional Blur", 2, FILTER, IMG, &[("Length", 30.0, 0.0, 400.0), ("Angle", 0.0, -360.0, 360.0)]),
            Glow => s("Glow / Bloom", 2, FILTER, IMG, &[("Threshold", 40.0, 0.0, 100.0), ("Radius", 25.0, 0.0, 300.0), ("Intensity", 100.0, 0.0, 400.0)]),
            Sharpen => s("Sharpen", 2, FILTER, IMG, &[("Amount", 60.0, 0.0, 400.0), ("Radius", 2.0, 0.2, 50.0)]),
            Chromatic => s("Chromatic Aberration", 3, FILTER, IMG, &[("Amount", 6.0, -200.0, 200.0), ("Angle", 0.0, -360.0, 360.0)]),
            Wave => s("Wave", 3, FILTER, IMG, &[("Amplitude", 12.0, -500.0, 500.0), ("Wavelength", 120.0, 2.0, 4000.0), ("Phase", 0.0, -1e4, 1e4)]),
            Pixelate => s("Pixelate", 3, FILTER, IMG, &[("Size", 12.0, 1.0, 400.0)]),
            Turbulence => s("Turbulence", 3, FILTER, IMG, &[("Amount", 20.0, -500.0, 500.0), ("Scale", 80.0, 2.0, 2000.0), ("Seed", 0.0, 0.0, 1000.0)]),
            SetAlpha => s("Set Alpha", 4, FILTER, IMG, &[]),
            MaskInvert => s("Invert Mask", 4, &[("Mask", Sock::Mask)], &[("Mask", Sock::Mask)], &[]),
            LumaKey => s("Luma Key", 4, FILTER, IM, &[("Low", 0.1, 0.0, 1.0), ("High", 0.4, 0.0, 1.0)]),
            ChromaKey => s("Chroma Key", 4, FILTER, IM, &[("Red", 0.0, 0.0, 1.0), ("Green", 1.0, 0.0, 1.0), ("Blue", 0.0, 0.0, 1.0), ("Tolerance", 0.3, 0.0, 1.8)]),
            Outline => s("Outline", 4, FILTER, IMG, &[("Size", 6.0, 0.0, 100.0), ("Red", 0.0, 0.0, 1.0), ("Green", 0.0, 0.0, 1.0), ("Blue", 0.0, 0.0, 1.0)]),
            Shadow => s("Drop Shadow", 4, FILTER, IMG, &[("Offset X", 12.0, -1000.0, 1000.0), ("Offset Y", 12.0, -1000.0, 1000.0), ("Blur", 10.0, 0.0, 300.0), ("Opacity", 60.0, 0.0, 100.0)]),
            Kind::Transform => s("Transform", 5, FILTER, IMG, &[("X", 0.0, -1e4, 1e4), ("Y", 0.0, -1e4, 1e4), ("Rotation", 0.0, -1e4, 1e4), ("Scale", 100.0, -1000.0, 1000.0)]),
            Flip => s("Flip", 5, FILTER, IMG, &[("Horizontal", 1.0, 0.0, 1.0), ("Vertical", 0.0, 0.0, 1.0)]),
            // As many pictures as are linked, bottom first, and one free input more (`Graph::slots`).
            Merge => s("Merge", 6, &[], IMG, &[]),
            Blend => s("Blend", 6, &[("Background", Sock::Image), ("Foreground", Sock::Image), ("Mask", Sock::Mask)], IMG, &[("Factor", 100.0, 0.0, 100.0)]),
            MaskMix => s("Mask Mix", 6, &[("A", Sock::Image), ("B", Sock::Image), ("Mask", Sock::Mask)], IMG, &[]),
            Output => s("Output", 6, IMG, &[], &[]),
            Addon(i) => return i.spec(),
        }
    }
}

/// Blend modes, by the number saved in files: new ones go at the end.
pub const BLENDS: [(&str, BlendMode); 17] = [
    ("Normal", BlendMode::SourceOver), ("Multiply", BlendMode::Multiply), ("Screen", BlendMode::Screen),
    ("Overlay", BlendMode::Overlay), ("Add", BlendMode::Plus), ("Soft Light", BlendMode::SoftLight),
    ("Color Dodge", BlendMode::ColorDodge), ("Difference", BlendMode::Difference),
    ("Darken", BlendMode::Darken), ("Lighten", BlendMode::Lighten), ("Color Burn", BlendMode::ColorBurn),
    ("Hard Light", BlendMode::HardLight), ("Exclusion", BlendMode::Exclusion),
    ("Hue", BlendMode::Hue), ("Saturation", BlendMode::Saturation), ("Color", BlendMode::Color), ("Luminosity", BlendMode::Luminosity),
];
/// The modes as the lists show them, by family: darkening, lightening, contrast, comparison,
/// colour components.
pub const BLEND_GROUPS: [&[usize]; 6] = [&[0], &[8, 1, 10], &[9, 2, 6, 4], &[3, 5, 11], &[7, 12], &[13, 14, 15, 16]];
pub fn blend_name(i: usize) -> &'static str { BLENDS[i.min(BLENDS.len() - 1)].0 }

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: u32,
    pub kind: Kind,
    pub pos: [f32; 2],
    pub muted: bool,
    pub preview: bool,
    /// Index into BLENDS (Layer, Group and Blend nodes).
    pub blend: usize,
    /// Stage object of the column (Layer nodes).
    pub obj: u32,
    pub params: Vec<Channel>,
    /// Group nodes: unfolded in the compositor.
    #[serde(default)]
    pub open: bool,
    /// Group nodes: the group is mixed on its own, then laid over the rest, as all were before
    /// 0.2.40. Otherwise the blend modes of its layers act on what is below it (see `through`).
    #[serde(default)]
    pub apart: bool,
    /// Group nodes, unfolded: room added round what the frame holds, on its left, top, right and
    /// bottom; less than nothing when it is drawn in.
    #[serde(default)]
    pub room: [f32; 4],
    /// What the node does in a graph spread out (see `Graph::spread_out`).
    #[serde(skip)]
    pub role: Role,
}
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Role {
    #[default]
    None,
    /// Only what an effect draws under its picture (a shadow, an outline).
    Under,
    /// Only what it adds to its picture (a glow).
    Over,
    /// From A to B as far as the opacity of the group `obj`.
    Fade,
}

/// `input` counts image sockets first, then one value socket per parameter.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Link { pub from: u32, pub out: usize, pub to: u32, pub input: usize }

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Graph { pub nodes: Vec<Node>, pub links: Vec<Link>, next: u32,
    /// Layers go into merges; false in files from before 0.2.38 (see `modernize`).
    #[serde(default)]
    pub(crate) merged: bool,
    /// Groups see through to what is below; false in files from before 0.2.40 (see `settle`).
    #[serde(default)]
    pub(crate) through: bool,
    /// Nodes were placed by hand: they are no longer put in order after each change.
    #[serde(default)]
    pub manual: bool,
    /// Modes of slots of merges (its node, the slot) that are not those of the layers behind them:
    /// in a graph spread out only.
    #[serde(skip)]
    pub modes: HashMap<(u32, usize), usize> }

const COL: [[u8; 3]; 4] = [[255, 170, 80], [120, 210, 250], [190, 140, 250], [160, 220, 120]];
/// `blend` is the Blend node that lays the layer over another, `end` the link by which it joins the others.
pub struct Chain { pub layer: u32, pub fx: Vec<u32>, pub blend: Option<u32>, pub end: Option<Link> }

impl Graph {
    pub fn new() -> Self {
        let mut g = Graph { nodes: vec![], links: vec![], next: 1, merged: true, through: true, manual: false, modes: HashMap::new() };
        g.add(Output, [540.0, 0.0]);
        g
    }
    pub fn add(&mut self, kind: Kind, pos: [f32; 2]) -> u32 {
        self.next += 1;
        let params = kind.spec().params.iter().enumerate()
            .map(|(i, p)| Channel::new(p.0, COL[i % 4], p.1, p.2, p.3)).collect();
        self.nodes.push(Node { id: self.next, kind, pos, muted: false, preview: false, blend: 0, obj: 0, params, open: false, apart: false, room: [0.0; 4], role: Role::None });
        self.next
    }
    pub fn node(&self, id: u32) -> Option<&Node> { self.nodes.iter().find(|n| n.id == id) }
    pub fn node_mut(&mut self, id: u32) -> Option<&mut Node> { self.nodes.iter_mut().find(|n| n.id == id) }
    pub fn source(&self, to: u32, input: usize) -> Option<Link> {
        self.links.iter().copied().find(|l| l.to == to && l.input == input)
    }
    pub fn output(&self) -> Option<u32> { self.nodes.iter().find(|n| n.kind == Output).map(|n| n.id) }

    pub fn out_type(&self, id: u32, out: usize) -> Option<Sock> {
        self.node(id)?.kind.spec().outputs.get(out).map(|o| o.1)
    }
    pub fn in_type(&self, id: u32, input: usize) -> Option<Sock> {
        let n = self.node(id)?;
        if n.kind == Merge { return (input <= self.slots(id)).then_some(Sock::Image) }
        let s = n.kind.spec();
        match s.inputs.get(input) {
            Some(i) => Some(i.1),
            None => (input < s.inputs.len() + n.params.len()).then_some(Sock::Value),
        }
    }
    pub(crate) fn reaches(&self, from: u32, target: u32) -> bool {
        from == target || self.links.iter().filter(|l| l.from == from).any(|l| self.reaches(l.to, target))
    }
    /// Connect, replacing whatever fed the input; a merge makes room instead. Refuses cycles and type mismatches
    /// (images and masks convert to each other through alpha).
    pub fn connect(&mut self, from: u32, out: usize, to: u32, input: usize) -> bool {
        let (Some(a), Some(b)) = (self.out_type(from, out), self.in_type(to, input)) else { return false };
        if (a == Sock::Value) != (b == Sock::Value) || self.reaches(to, from) { return false }
        if self.node(to).is_some_and(|n| n.kind == Merge) { self.slot_in(from, out, to, input); return true }
        self.links.retain(|l| !(l.to == to && l.input == input));
        self.links.push(Link { from, out, to, input });
        true
    }
    /// Insert a node on an existing link.
    pub fn splice(&mut self, id: u32, l: Link) -> bool {
        match self.splice_ports(id, l) {
            Some((i, o)) => {
                let before = self.links.clone();
                self.unlink(|x| *x == l);
                let done = self.connect(l.from, l.out, id, i) && self.connect(id, o, l.to, l.input);
                if !done { self.links = before }
                done
            }
            None => false,
        }
    }
    /// The input and output of node `id` that splicing it into `l` would use.
    pub fn splice_ports(&self, id: u32, l: Link) -> Option<(usize, usize)> {
        let n = self.node(id)?;
        let s = n.kind.spec();
        let t = self.out_type(l.from, l.out)?;
        let fits = |x: Sock| (x == Sock::Value) == (t == Sock::Value);
        let input = if n.kind == Blend { Some(1) } else {
            (0..s.inputs.len() + n.params.len()).find(|i| self.in_type(id, *i).is_some_and(fits))
        };
        let out = s.outputs.iter().position(|o| fits(o.1));
        match (input, out) {
            (Some(i), Some(o)) if self.links.contains(&l) && id != l.from && id != l.to => Some((i, o)),
            _ => None,
        }
    }
    /// Delete a node; what fed its main input now feeds its consumers.
    pub fn remove(&mut self, id: u32) {
        self.extract(id);
        self.nodes.retain(|n| n.id != id);
    }
    /// Where each layer joins the picture shown: a merge or a blend, its input and the layer, whose effects
    /// and mask are passed over. A layer used in several places counts at the topmost one; those
    /// that join nowhere (alone at the bottom, or used as a mask only) are left out.
    pub fn joins(&self) -> Vec<(u32, usize, u32)> {
        let (mut out, mut seen): (Vec<(u32, usize, u32)>, Vec<u32>) = (vec![], vec![]);
        let mut todo: Vec<u32> = self.output().into_iter().collect();
        while let Some(id) = todo.pop() {
            if seen.contains(&id) { continue }
            seen.push(id);
            let Some(n) = self.node(id) else { continue };
            if n.kind == Blend && !n.muted {
                if let Some(o) = self.source(id, 1).and_then(|l| self.layer_behind(l.from)).filter(|o| out.iter().all(|j| j.2 != *o)) { out.push((id, 1, o)) }
            }
            if n.kind == Merge {
                let slots = self.slot_links(id);
                if n.muted { todo.extend(slots.first().map(|l| l.from)); continue }
                for l in slots.iter().rev() {
                    if let Some(o) = self.layer_behind(l.from).filter(|o| out.iter().all(|j| j.2 != *o)) { out.push((id, l.input, o)) }
                }
                todo.extend(slots.iter().map(|l| l.from));
                continue;
            }
            // The background last on the pile: from the top of the scene down. What a muted blend
            // would add, and what only makes a mask, is not shown.
            for i in (0..n.kind.spec().inputs.len()).rev() {
                if self.in_type(id, i) == Some(Sock::Mask) || n.muted && i > 0 { continue }
                todo.extend(self.source(id, i).map(|l| l.from));
            }
        }
        out
    }
    /// The layer whose picture, with its effects, comes out of a node.
    fn layer_behind(&self, mut id: u32) -> Option<u32> {
        for _ in 0..=self.nodes.len() {
            let n = self.node(id)?;
            if n.role != Role::None { return None }
            match n.kind {
                Layer => return (!n.muted).then_some(n.obj),
                // Laid over nothing, a blend only masks or fades it.
                Blend if !n.muted && self.source(id, 0).is_none() => id = self.source(id, 1)?.from,
                Group | Merge | Blend | MaskMix | Output => return None,
                _ => id = self.source(id, 0)?.from,
            }
        }
        None
    }
    /// How far, in scene units, effects at `frame` can carry what is beyond an edge across it
    /// (blurs, glows, shadows, shifts): what must be rendered past the frame for its edges to
    /// come out right.
    pub fn reach(&self, frame: f32) -> f32 {
        self.nodes.iter().filter(|n| !n.muted).map(|n| {
            let v = |i: usize| n.params.get(i).map_or(0.0, |c| c.eval(frame).abs());
            match n.kind {
                Gaussian => 3.0 * v(0),
                Glow => 6.0 * v(1),
                Sharpen => 3.0 * v(1),
                Directional | Chromatic | Wave | Turbulence | Outline | Pixelate => v(0),
                Shadow => v(0).max(v(1)) + 3.0 * v(2),
                Kind::Transform => v(0).max(v(1)),
                Addon(a) => a.def().map_or(0.0, |d| d.reach(&d.values(|k| n.params.iter().find(|c| c.name == k).map(|c| c.eval(frame)))).unwrap_or(0.0)),
                _ => 0.0,
            }
        }).sum()
    }
    /// Nodes of addon effects take the parameters the addon has now: those it gained at their
    /// default, those it lost dropped, the others with their value, keys and links.
    pub fn sync_addons(&mut self) {
        for i in 0..self.nodes.len() {
            let Addon(a) = self.nodes[i].kind else { continue };
            let Some(d) = a.def() else { continue };
            let n = &mut self.nodes[i];
            let same = n.params.len() == d.params().len() && n.params.iter().zip(d.params()).all(|(c, p)| c.name == p.0 && c.min == p.2 && c.max == p.3);
            if same { continue }
            let old = std::mem::take(&mut n.params);
            n.params = d.params().iter().enumerate().map(|(i, p)| match old.iter().find(|c| c.name == p.0) {
                Some(c) => { let mut c = c.clone(); (c.min, c.max, c.default) = (p.2, p.3, c.default.clamp(p.2, p.3)); c }
                None => Channel::new(p.0, COL[i % 4], p.1, p.2, p.3),
            }).collect();
            let (id, first) = (n.id, n.kind.spec().inputs.len());
            self.links.retain_mut(|l| {
                if l.to != id || l.input < first { return true }
                let at = old.get(l.input - first).and_then(|c| d.params().iter().position(|p| p.0 == c.name));
                if let Some(k) = at { l.input = first + k }
                at.is_some()
            });
        }
    }
}

// ---------------------------------------------------------------- evaluation

pub struct Ctx<'a> {
    pub graph: &'a Graph,
    /// Renders a column in camera space at w × h.
    pub layer: &'a (dyn Fn(u32) -> Pixmap + 'a),
    pub w: u32,
    pub h: u32,
    /// Opacity of a group, 0 when it is hidden.
    pub group: &'a (dyn Fn(u32) -> f32 + 'a),
    /// Output pixels per scene pixel.
    pub scale: f32,
    pub frame: f32,
    /// Blend layers in linear light.
    pub linear: bool,
    /// Where the camera frame's top left corner sits in the images, in pixels: they may reach
    /// past the frame. Patterns (noise, waves, pixels) stay put on the scene whatever the margin.
    pub origin: [f32; 2],
    pub memo: HashMap<u32, Arc<Pixmap>>,
    /// What a layer shows at this frame, as a number: equal numbers, equal pictures.
    pub layer_key: &'a (dyn Fn(u32) -> u64 + 'a),
    /// Pictures kept from frame to frame and from render to render, by what they show.
    pub store: Option<&'a Mutex<Store>>,
    pub keys: HashMap<u32, u64>,
    /// The onion skins shown among the layers, None in renders.
    pub skins: Option<&'a Skins<'a>>,
}
/// Onion skins laid in the composite, each right under its layer.
pub struct Skins<'a> {
    /// Where layers join the picture (see `Graph::joins`).
    pub joins: Vec<(u32, usize, u32)>,
    /// The layer of each skin, those to paint first coming first.
    pub layers: Vec<u32>,
    /// A skin in camera space at w × h, and what it shows as a number.
    pub draw: &'a (dyn Fn(usize) -> Pixmap + 'a),
    pub key: &'a (dyn Fn(usize) -> u64 + 'a),
}
impl Skins<'_> {
    /// The skins to lay under what comes in by an input of a node.
    fn under(&self, id: u32, input: usize) -> impl Iterator<Item = usize> + '_ {
        let obj = self.joins.iter().find(|j| (j.0, j.1) == (id, input)).map(|j| j.2);
        self.layers.iter().enumerate().filter(move |l| Some(*l.1) == obj).map(|l| l.0)
    }
}
/// What stands for a skin in a `Quick` program: numbers no layer reaches.
pub fn skin_leaf(i: usize) -> u32 { u32::MAX - i as u32 }

/// Node pictures kept by what they show (see `Ctx::key`): a drawing held over several frames,
/// a still background or a noise that does not move is worked out once. Only the part with
/// something in it is kept; the least recently used go past the budget.
#[derive(Default)]
pub struct Store { map: HashMap<u64, (Kept, u64)>, bytes: usize, tick: u64 }
enum Kept { Empty(u32, u32), Whole(Arc<Pixmap>), Part(Pixmap, i32, i32, u32, u32) }
impl Kept {
    fn bytes(&self) -> usize {
        match self { Kept::Empty(..) => 64, Kept::Whole(p) => p.data().len(), Kept::Part(p, ..) => p.data().len() }
    }
}
pub fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
impl Store {
    const BUDGET: usize = 768 << 20;
    pub fn get(&mut self, k: u64) -> Option<Arc<Pixmap>> {
        self.tick += 1;
        let t = self.tick;
        let e = self.map.get_mut(&k)?;
        e.1 = t;
        Some(match &e.0 {
            Kept::Empty(w, h) => Arc::new(blank(*w, *h)),
            Kept::Whole(p) => p.clone(),
            Kept::Part(p, x, y, w, h) => Arc::new(paste(p, *x, *y, *w, *h)),
        })
    }
    pub fn put(&mut self, k: u64, p: &Arc<Pixmap>) {
        let (w, h) = (p.width(), p.height());
        let kept = match content(p, 0) {
            None => Kept::Empty(w, h),
            Some(r) if mostly(r, w, h) => Kept::Whole(p.clone()),
            Some(r) => match p.clone_rect(r) { Some(c) => Kept::Part(c, r.x(), r.y(), w, h), None => Kept::Whole(p.clone()) },
        };
        let size = kept.bytes();
        if size > Self::BUDGET / 4 { return }
        self.tick += 1;
        if let Some(old) = self.map.insert(k, (kept, self.tick)) { self.bytes -= old.0.bytes() }
        self.bytes += size;
        while self.bytes > Self::BUDGET {
            let Some(&old) = self.map.iter().min_by_key(|e| e.1 .1).map(|e| e.0) else { break };
            if let Some(e) = self.map.remove(&old) { self.bytes -= e.0.bytes() }
        }
    }
    #[cfg(test)]
    pub fn len(&self) -> usize { self.map.len() }
}
/// A part placed in an empty picture of `w` × `h`.
fn paste(part: &Pixmap, x: i32, y: i32, w: u32, h: u32) -> Pixmap {
    let mut o = blank(w, h);
    o.draw_pixmap(x, y, part.as_ref(), &PixmapPaint { blend_mode: BlendMode::Source, ..Default::default() }, Transform::identity(), None);
    o
}
/// `r` covers most of a `w` × `h` picture: not worth cutting out.
fn mostly(r: tiny_skia::IntRect, w: u32, h: u32) -> bool { r.width() as u64 * r.height() as u64 * 10 > w as u64 * h as u64 * 7 }
/// How far past the drawn part a filter reaches, in pixels; None for those that move the
/// whole picture about (it is worked on whole).
fn margin(kind: Kind, v: &[f32], s: f32) -> Option<u32> {
    let a = |i: usize| v.get(i).map_or(0.0, |x| x.abs()) * s;
    let px = match kind {
        Hsv | Balance | BrightContrast | Invert | Levels | Tint | Posterize | LumaKey | ChromaKey => 0.0,
        Gaussian => 3.0 * a(0).ceil(),
        Sharpen => 3.0 * a(1).max(0.8).ceil(),
        Glow => 6.0 * a(1),
        Directional | Chromatic | Wave | Turbulence | Outline | Pixelate => a(0),
        Shadow => a(0).max(a(1)) + 3.0 * a(2).ceil(),
        _ => return None,
    };
    Some(px.ceil().min(1e6) as u32 + 4)
}

impl Ctx<'_> {
    fn empty(&self) -> Arc<Pixmap> { Arc::new(blank(self.w, self.h)) }
    /// The canvas of the file (the camera frame) in the images, in pixels: left, top, right, bottom.
    fn canvas(&self) -> [u32; 4] {
        let (x0, y0) = (self.origin[0].round().max(0.0) as u32, self.origin[1].round().max(0.0) as u32);
        [x0.min(self.w), y0.min(self.h), self.w.saturating_sub(x0).max(x0), self.h.saturating_sub(y0).max(y0)]
    }
    /// What node `id` shows at this frame, as a number: two nodes, or the same node at two
    /// frames, with equal numbers show equal pictures. Worked out without drawing anything.
    pub fn key(&mut self, id: u32) -> u64 {
        use std::hash::{Hash, Hasher};
        if let Some(k) = self.keys.get(&id) { return *k }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        // The card and the CPU may differ by a unit here and there: pictures of one are not the other's.
        (self.w, self.h, self.scale.to_bits(), self.origin.map(f32::to_bits), self.linear, crate::gpu_fx::active().is_some()).hash(&mut h);
        let graph = self.graph;
        if let Some(n) = graph.node(id) {
            std::mem::discriminant(&n.kind).hash(&mut h);
            // The mode of a layer changes the merge it goes into, not its own picture.
            (n.muted, if n.kind == Blend { n.blend } else { 0 }).hash(&mut h);
            (n.role as u8).hash(&mut h);
            if n.role == Role::Fade { (self.group)(n.obj).to_bits().hash(&mut h) }
            for i in 0..n.params.len() { self.param(n, i).to_bits().hash(&mut h) }
            match n.kind {
                Layer => (self.layer_key)(n.obj).hash(&mut h),
                Group => (self.group)(n.obj).to_bits().hash(&mut h),
                Addon(a) => {
                    a.key().hash(&mut h);
                    if let Some(d) = a.def() { (d.hash, a.failed().is_some()).hash(&mut h); if d.animated { self.frame.to_bits().hash(&mut h) } }
                }
                _ => {}
            }
            if n.kind == Merge {
                for l in graph.slot_links(id) {
                    (graph.link_mode(&l), self.key(l.from)).hash(&mut h);
                    if let Some(s) = self.skins { for k in s.under(id, l.input) { (s.key)(k).hash(&mut h) } }
                }
            }
            for i in 0..n.kind.spec().inputs.len() {
                let k = graph.source(id, i).map_or(0, |l| self.key(l.from));
                (i, k).hash(&mut h);
                if let Some(s) = self.skins { for k in s.under(id, i) { (s.key)(k).hash(&mut h) } }
            }
        }
        let k = h.finish();
        self.keys.insert(id, k);
        k
    }
    /// What the output shows, as a number (see `key`).
    pub fn output_key(&mut self) -> u64 {
        match self.graph.output().and_then(|o| self.graph.source(o, 0)) { Some(l) => self.key(l.from), None => 0 }
    }
    pub fn output(&mut self) -> Arc<Pixmap> {
        match self.graph.output().and_then(|o| self.graph.source(o, 0)) {
            Some(l) => self.image(l.from),
            None => self.empty(),
        }
    }
    fn input(&mut self, id: u32, i: usize) -> Option<Arc<Pixmap>> {
        let l = self.graph.source(id, i)?;
        Some(self.image(l.from))
    }
    /// Parameter value: a linked Value node wins over the channel.
    fn param(&self, n: &Node, i: usize) -> f32 {
        let c = &n.params[i];
        match self.graph.source(n.id, n.kind.spec().inputs.len() + i) {
            Some(l) => self.value(l.from).clamp(c.min, c.max),
            None => c.eval(self.frame),
        }
    }
    pub fn value(&self, id: u32) -> f32 {
        let Some(n) = self.graph.node(id) else { return 0.0 };
        match n.kind {
            Value => self.param(n, 0),
            Time => self.frame * self.param(n, 0) + self.param(n, 1),
            MathAdd => self.param(n, 0) + self.param(n, 1),
            MathMul => self.param(n, 0) * self.param(n, 1),
            _ => 0.0,
        }
    }
    pub fn image(&mut self, id: u32) -> Arc<Pixmap> {
        if let Some(p) = self.memo.get(&id) { return p.clone() }
        let kept = self.store.is_some() && self.graph.node(id).is_some_and(|n| !matches!(n.kind, Output | Value | Time | MathAdd | MathMul));
        let key = if kept { Some(self.key(id)) } else { None };
        if let (Some(k), Some(s)) = (key, self.store) {
            if let Some(p) = lock(s).get(k) { self.memo.insert(id, p.clone()); return p }
        }
        let out = self.compute(id);
        if let (Some(k), Some(s)) = (key, self.store) { lock(s).put(k, &out) }
        self.memo.insert(id, out.clone());
        out
    }
    /// A filter worked on the drawn part of the picture only, and as far round it as it
    /// reaches: the same picture, without working through empty space.
    fn local(&self, kind: Kind, src: &Pixmap, v: &[f32], s: f32) -> Pixmap {
        let Some(m) = margin(kind, v, s) else { return apply(kind, src, v, s, self.origin) };
        let Some(r) = content(src, m) else { return blank(src.width(), src.height()) };
        if mostly(r, src.width(), src.height()) { return apply(kind, src, v, s, self.origin) }
        let Some(part) = src.clone_rect(r) else { return apply(kind, src, v, s, self.origin) };
        let f = apply(kind, &part, v, s, [self.origin[0] - r.x() as f32, self.origin[1] - r.y() as f32]);
        paste(&f, r.x(), r.y(), src.width(), src.height())
    }
    /// The effect of an addon, on the drawn part of the picture and as far as it says it reaches.
    /// Without a graphics card, or once refused by it, the picture stays as it is.
    fn addon(&self, a: crate::addons::AddonId, n: &Node, src: &Pixmap) -> Option<Pixmap> {
        let d = a.def()?;
        if a.failed().is_some() { return None }
        let v = d.values(|k| n.params.iter().position(|c| c.name == k).map(|i| self.param(n, i)));
        let g = crate::gpu_fx::for_addons()?;
        let size = [self.w as f32 - 2.0 * self.origin[0], self.h as f32 - 2.0 * self.origin[1]].map(|x| x / self.scale);
        let run = |p: &Pixmap, org: [f32; 2]| g.addon(&d, p, &v, self.scale, org, size, self.frame + 1.0).unwrap_or_else(|e| { a.fail(e); None });
        let (w, h) = (src.width(), src.height());
        let Some(m) = d.reach(&v).filter(|_| !d.generator) else { return run(src, self.origin) };
        let Some(r) = content(src, (m * self.scale).ceil().min(1e6) as u32 + 4) else { return Some(blank(w, h)) };
        if mostly(r, w, h) { return run(src, self.origin) }
        let part = src.clone_rect(r)?;
        Some(paste(&run(&part, [self.origin[0] - r.x() as f32, self.origin[1] - r.y() as f32])?, r.x(), r.y(), w, h))
    }
    /// One picture over another, in a blend mode.
    fn lay(&self, out: &mut Pixmap, fg: &Pixmap, mode: usize, opacity: f32) {
        if self.linear { over_linear(out, fg, mode, opacity) } else { over(out, fg, BLENDS[mode.min(BLENDS.len() - 1)].1, opacity) }
    }
    /// The background of a blend, with the onion skins of the layer coming in by `input` over it.
    fn with_skins(&self, bg: Arc<Pixmap>, id: u32, input: usize) -> Arc<Pixmap> {
        let Some(s) = self.skins.filter(|s| s.under(id, input).next().is_some()) else { return bg };
        let mut out = (*bg).clone();
        for i in s.under(id, input) {
            let g = (s.draw)(i);
            if self.linear { over_linear(&mut out, &g, 0, 1.0); continue }
            // By hand: its colours may be stronger than its opacity (see `render::skin_light`).
            for (o, g) in out.data_mut().chunks_exact_mut(4).zip(g.data().chunks_exact(4)).filter(|p| p.1[3] > 0) {
                for c in 0..4 { o[c] = (g[c] as u32 + (o[c] as u32 * (255 - g[3] as u32) + 127) / 255).min(255) as u8 }
            }
        }
        Arc::new(out)
    }
    fn compute(&mut self, id: u32) -> Arc<Pixmap> {
        let graph = self.graph;
        let Some(n) = graph.node(id) else { return self.empty() };
        let v: Vec<f32> = (0..n.params.len()).map(|i| self.param(n, i)).collect();
        let (w, h, s) = (self.w, self.h, self.scale);
        match n.kind {
            Layer => return if n.muted { self.empty() } else { Arc::new((self.layer)(n.obj)) },
            // Generated images are the size of the canvas: the margin round the frame stays empty.
            Solid => {
                let mut p = blank(w, h);
                let [x0, y0, x1, y1] = self.canvas();
                if let (false, Some(r)) = (n.muted, tiny_skia::Rect::from_ltrb(x0 as f32, y0 as f32, x1 as f32, y1 as f32)) {
                    let mut paint = tiny_skia::Paint::default();
                    paint.set_color(color(v[0], v[1], v[2], v[3]));
                    p.fill_rect(r, &paint, Transform::identity(), None);
                }
                return Arc::new(p);
            }
            NoiseTex => {
                let [x0, y0, x1, y1] = self.canvas();
                // A large grain changes slowly from pixel to pixel: worked out every k pixels,
                // its finest detail still several pixels wide, and smoothly filled in between.
                let k = ((v[0] * s / 8.0).floor() as u32).clamp(1, 8);
                if let Some(p) = crate::gpu_fx::active().and_then(|g| g.noise(w, h, [x0, y0, x1, y1], k, &v, s, self.origin)) { return Arc::new(p) }
                return Arc::new(noise_cpu(w, h, [x0, y0, x1, y1], k, &v, s, self.origin));
            }
            Value | Time | MathAdd | MathMul => return self.empty(),
            Addon(a) if a.def().is_some_and(|d| d.generator) => {
                if n.muted { return self.empty() }
                return self.addon(a, n, &blank(w, h)).map_or_else(|| self.empty(), Arc::new);
            }
            Group => {
                let o = if n.muted { 0.0 } else { (self.group)(n.obj).clamp(0.0, 1.0) };
                if o <= 0.0 { return self.empty() }
                let Some(i) = self.input(id, 0) else { return self.empty() };
                if o >= 1.0 { return i }
                let mut p = blank(w, h);
                p.draw_pixmap(0, 0, (*i).as_ref(), &PixmapPaint { opacity: o, ..Default::default() }, Transform::identity(), None);
                return Arc::new(p);
            }
            Output => return self.input(id, 0).unwrap_or_else(|| self.empty()),
            MaskInvert => {
                let Some(i) = self.input(id, 0) else { return self.empty() };
                if n.muted { return i }
                let mut p = blank(w, h);
                zip(&mut p, &i, |o, m| o.copy_from_slice(&[255 - m[3]; 4]));
                return Arc::new(p);
            }
            Blend => {
                let bg = self.input(id, 0).unwrap_or_else(|| self.empty());
                if n.muted { return bg }
                let Some(fg) = self.input(id, 1) else { return bg };
                let bg = self.with_skins(bg, id, 1);
                let fg = match self.input(id, 2) { Some(m) => Arc::new(masked(&fg, &m)), None => fg };
                let mut out = (*bg).clone();
                self.lay(&mut out, &fg, n.blend, (v[0] / 100.0).clamp(0.0, 1.0));
                return Arc::new(out);
            }
            Merge => {
                let slots = graph.slot_links(id);
                let Some(first) = slots.first() else { return self.empty() };
                let skinned = !n.muted && self.skins.is_some_and(|s| s.under(id, first.input).next().is_some());
                let (mut out, rest) = if skinned { (self.empty(), &slots[..]) } else { (self.image(first.from), &slots[1..]) };
                if n.muted { return out }
                for l in rest {
                    let fg = self.image(l.from);
                    out = self.with_skins(out, id, l.input);
                    self.lay(Arc::make_mut(&mut out), &fg, graph.link_mode(l), 1.0);
                }
                return out;
            }
            MaskMix => {
                let a = self.input(id, 0).unwrap_or_else(|| self.empty());
                if n.muted { return a }
                let b = self.input(id, 1).unwrap_or_else(|| self.empty());
                if n.role == Role::Fade {
                    let k = ((self.group)(n.obj).clamp(0.0, 1.0) * 255.0).round() as u32;
                    let mut p = (*a).clone();
                    zip(&mut p, &b, |o, b| for i in 0..4 { o[i] = ((o[i] as u32 * (255 - k) + b[i] as u32 * k + 127) / 255) as u8 });
                    return Arc::new(p);
                }
                let Some(m) = self.input(id, 2) else { return a };
                return Arc::new(lerp(&a, &b, &m));
            }
            _ => {}
        }
        let Some(src) = self.input(id, 0) else { return self.empty() };
        if n.muted { return src }
        let mask = self.input(id, 1);
        if n.kind == SetAlpha { return match mask { Some(m) => Arc::new(masked(&src, &m)), None => src } }
        let out = if let Addon(a) = n.kind {
            match self.addon(a, n, &src) { Some(p) => p, None => return src }
        } else { self.local(n.kind, &src, &v, s) };
        let mut out = match mask { Some(m) => lerp(&src, &out, &m), None => out };
        match n.role {
            // What it shows past the picture, as strong as if the picture were not over it.
            Role::Under => zip(&mut out, &src, |o, s| {
                let a = 255 - s[3] as u32;
                for i in 0..4 { o[i] = if a == 0 { 0 } else { (((o[i].saturating_sub(s[i])) as u32 * 255 + a / 2) / a).min(255) as u8 } }
                for i in 0..3 { o[i] = o[i].min(o[3]) }
            }),
            Role::Over => zip(&mut out, &src, |o, s| for i in 0..4 { o[i] = o[i].saturating_sub(s[i]) }),
            _ => {}
        }
        Arc::new(out)
    }
}

/// The graph as the viewer mixes it on the graphics card while it draws: layers, blend modes,
/// opacity and masks, nothing that needs working out beforehand.
#[derive(Clone, Debug, PartialEq)]
pub enum Quick {
    Layer(u32),
    /// `fg` (times the mask's alpha, and `k`) blended over `bg` with mode `mode`.
    Blend { bg: Option<Box<Quick>>, fg: Box<Quick>, mask: Option<Box<Quick>>, mode: usize, k: f32 },
    /// The image times the mask's alpha.
    Alpha(Box<Quick>, Box<Quick>),
    /// The mask's alpha turned round, in all four channels.
    Invert(Box<Quick>),
    /// A where the mask is clear, B where it is set.
    Mix(Option<Box<Quick>>, Option<Box<Quick>>, Box<Quick>),
    Fade(Box<Quick>, f32),
}
impl Ctx<'_> {
    /// The graph as a `Quick` program, `Some(None)` when it shows nothing; `None` when a node
    /// needs working out beforehand. With `skip`, such nodes are passed over instead (their
    /// image input shown as it is; generated images left out), as the viewer does without
    /// effect preview. With `flat`, every blend mode shows as Normal.
    pub fn quick(&self, skip: bool, flat: bool) -> Option<Option<Quick>> {
        let Some(o) = self.graph.output() else { return Some(None) };
        self.quick_in(o, 0, (skip, flat), 0)
    }
    fn quick_in(&self, id: u32, i: usize, how: (bool, bool), depth: u32) -> Option<Option<Quick>> {
        match self.graph.source(id, i) { Some(l) => self.quick_of(l.from, how, depth + 1), None => Some(None) }
    }
    fn quick_skins(&self, bg: Option<Quick>, id: u32, input: usize) -> Option<Quick> {
        let Some(s) = self.skins else { return bg };
        s.under(id, input).fold(bg, |bg, i| Some(Quick::Blend { bg: bg.map(Box::new), fg: Box::new(Quick::Layer(skin_leaf(i))), mask: None, mode: 0, k: 1.0 }))
    }
    fn quick_of(&self, id: u32, how: (bool, bool), depth: u32) -> Option<Option<Quick>> {
        if depth > 200 { return None }
        let n = self.graph.node(id)?;
        let b = |q: Option<Quick>| q.map(Box::new);
        let input = |i: usize| self.quick_in(id, i, how, depth);
        let (skip, flat) = how;
        let shown = |m: usize| if flat { 0 } else { m.min(BLENDS.len() - 1) };
        Some(match n.kind {
            Layer => (!n.muted).then_some(Quick::Layer(n.obj)),
            Output => input(0)?,
            Group => {
                let o = if n.muted { 0.0 } else { (self.group)(n.obj).clamp(0.0, 1.0) };
                if o <= 0.0 { return Some(None) }
                let i = input(0)?;
                if o >= 1.0 { i } else { i.map(|i| Quick::Fade(Box::new(i), o)) }
            }
            MaskInvert => {
                let i = input(0)?;
                if n.muted { i } else { Some(Quick::Invert(Box::new(i?))) }
            }
            Blend => {
                let bg = input(0)?;
                if n.muted { return Some(bg) }
                let Some(fg) = input(1)? else { return Some(bg) };
                let mask = input(2)?;
                let bg = self.quick_skins(bg, id, 1);
                Some(Quick::Blend { bg: b(bg), fg: Box::new(fg), mask: b(mask), mode: shown(n.blend), k: (self.param(n, 0) / 100.0).clamp(0.0, 1.0) })
            }
            Merge => {
                let mut all: Option<Quick> = None;
                for l in self.graph.slot_links(id) {
                    let fg = self.quick_of(l.from, how, depth + 1)?;
                    if n.muted { return Some(fg) }
                    let Some(fg) = fg else { continue };
                    all = self.quick_skins(all, id, l.input);
                    all = Some(match all { None => fg, bg => Quick::Blend { bg: b(bg), fg: Box::new(fg), mask: None, mode: shown(self.graph.link_mode(&l)), k: 1.0 } });
                }
                all
            }
            MaskMix if n.role == Role::Fade => {
                let k = (self.group)(n.obj).clamp(0.0, 1.0);
                // Each fade shows what is below twice: many of them are worked out beforehand.
                if self.linear || depth > 40 || self.graph.nodes.iter().filter(|n| n.role == Role::Fade).count() > 4 { return None }
                let part = |q: Option<Quick>, k: f32| q.map(|q| Quick::Fade(Box::new(q), k));
                match (part(input(0)?, 1.0 - k), part(input(1)?, k)) {
                    (Some(a), Some(b)) => Some(Quick::Blend { bg: Some(Box::new(a)), fg: Box::new(b), mask: None, mode: crate::through::ADD, k: 1.0 }),
                    (a, b) => a.or(b),
                }
            }
            MaskMix => {
                let a = input(0)?;
                if n.muted { return Some(a) }
                let bb = input(1)?;
                match input(2)? { Some(m) => Some(Quick::Mix(b(a), b(bb), Box::new(m))), None => a }
            }
            SetAlpha => {
                let src = input(0)?;
                if n.muted { return Some(src) }
                match (src, input(1)?) { (Some(s), Some(m)) => Some(Quick::Alpha(Box::new(s), Box::new(m))), (s, None) => s, (None, _) => None }
            }
            Value | Time | MathAdd | MathMul => None,
            _ if !skip => return None,
            Solid | NoiseTex => None,
            Addon(a) if a.def().is_some_and(|d| d.generator) => None,
            // Its picture is already there: only the shadow or the glow is left out.
            _ if n.role != Role::None => None,
            _ => input(0)?,
        })
    }
}

pub fn blank(w: u32, h: u32) -> Pixmap { Pixmap::new(w.max(1), h.max(1)).expect("pixmap size") }
fn color(r: f32, g: f32, b: f32, a: f32) -> tiny_skia::Color {
    let c = |v: f32| v.clamp(0.0, 1.0);
    tiny_skia::Color::from_rgba(c(r), c(g), c(b), c(a)).unwrap_or(tiny_skia::Color::BLACK)
}
fn rows(p: &mut Pixmap, f: impl Fn(u32, u32, &mut [u8]) + Sync) {
    let w = p.width() as usize * 4;
    p.data_mut().par_chunks_exact_mut(w).enumerate()
        .for_each(|(y, row)| for (x, o) in row.chunks_exact_mut(4).enumerate() { f(x as u32, y as u32, o) });
}
fn zip(p: &mut Pixmap, src: &Pixmap, f: impl Fn(&mut [u8], &[u8]) + Sync) {
    p.data_mut().par_chunks_mut(16384).zip(src.data().par_chunks(16384))
        .for_each(|(a, b)| for (a, b) in a.chunks_exact_mut(4).zip(b.chunks_exact(4)) { f(a, b) });
}
/// Multiply an image by a mask's alpha.
fn masked(src: &Pixmap, m: &Pixmap) -> Pixmap {
    let mut p = src.clone();
    zip(&mut p, m, |o, m| for c in o { *c = ((*c as u32 * m[3] as u32 + 127) / 255) as u8 });
    p
}
fn lerp(a: &Pixmap, b: &Pixmap, m: &Pixmap) -> Pixmap {
    let mut p = masked(b, m);
    let mut inv = blank(m.width(), m.height());
    zip(&mut inv, m, |o, m| o.copy_from_slice(&[255 - m[3]; 4]));
    let rest = masked(a, &inv);
    zip(&mut p, &rest, |o, r| for i in 0..4 { o[i] = o[i].saturating_add(r[i]) });
    p
}
/// Straight-alpha colour map.
fn map(src: &Pixmap, f: impl Fn([f32; 3]) -> [f32; 3] + Sync) -> Pixmap {
    let mut p = src.clone();
    rows(&mut p, |_, _, o| {
        if o[3] == 0 { return }
        let a = o[3] as f32;
        let c = f([o[0] as f32 / a, o[1] as f32 / a, o[2] as f32 / a]);
        for i in 0..3 { o[i] = (c[i].clamp(0.0, 1.0) * a + 0.5) as u8 }
    });
    p
}
/// Resample: `f` maps an output pixel to a source position.
fn warp(src: &Pixmap, f: impl Fn(f32, f32) -> (f32, f32) + Sync) -> Pixmap {
    let mut p = blank(src.width(), src.height());
    rows(&mut p, |x, y, o| { let (u, v) = f(x as f32, y as f32); o.copy_from_slice(&bilinear(src, u, v)) });
    p
}
fn bilinear(p: &Pixmap, x: f32, y: f32) -> [u8; 4] {
    let (w, h) = (p.width() as i32, p.height() as i32);
    let (fx, fy) = (x.floor(), y.floor());
    if !(-1.0..=w as f32).contains(&fx) || !(-1.0..=h as f32).contains(&fy) { return [0; 4] }
    let (tx, ty) = (x - fx, y - fy);
    let at = |dx: i32, dy: i32| -> [f32; 4] {
        let (i, j) = (fx as i32 + dx, fy as i32 + dy);
        if i < 0 || j < 0 || i >= w || j >= h { return [0.0; 4] }
        let k = ((j * w + i) * 4) as usize;
        let d = &p.data()[k..k + 4];
        [d[0] as f32, d[1] as f32, d[2] as f32, d[3] as f32]
    };
    let (a, b, c, d) = (at(0, 0), at(1, 0), at(0, 1), at(1, 1));
    std::array::from_fn(|i| {
        let t = a[i] + (b[i] - a[i]) * tx;
        let u = c[i] + (d[i] - c[i]) * tx;
        (t + (u - t) * ty + 0.5) as u8
    })
}

/// Gaussian approximated by three box passes per axis.
pub fn blur(src: &Pixmap, sigma: f32) -> Pixmap {
    let r = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).round() as usize;
    if r == 0 { return src.clone() }
    let (w, h) = (src.width() as usize, src.height() as usize);
    let pass = |d: &[u8], w: usize| -> Vec<u8> {
        let mut out = d.to_vec();
        out.par_chunks_exact_mut(w * 4).for_each(|row| {
            let mut tmp = vec![0u8; row.len()];
            for _ in 0..3 {
                tmp.copy_from_slice(row);
                let n = (2 * r + 1) as u32;
                let mut sum = [0u32; 4];
                for x in 0..r.min(w) { for c in 0..4 { sum[c] += tmp[x * 4 + c] as u32 } }
                for x in 0..w {
                    if x + r < w { for c in 0..4 { sum[c] += tmp[(x + r) * 4 + c] as u32 } }
                    if x > r { for c in 0..4 { sum[c] -= tmp[(x - r - 1) * 4 + c] as u32 } }
                    for c in 0..4 { row[x * 4 + c] = ((sum[c] + n / 2) / n) as u8 }
                }
            }
        });
        out
    };
    let flip = |d: &[u8], w: usize, h: usize| -> Vec<u8> {
        let mut out = vec![0u8; d.len()];
        out.par_chunks_exact_mut(h * 4).enumerate().for_each(|(x, col)| {
            for y in 0..h { col[y * 4..y * 4 + 4].copy_from_slice(&d[(y * w + x) * 4..(y * w + x) * 4 + 4]) }
        });
        out
    };
    let a = flip(&pass(src.data(), w), w, h);
    let b = flip(&pass(&a, h), h, w);
    let mut p = blank(w as u32, h as u32);
    p.data_mut().copy_from_slice(&b);
    p
}

/// Blend modes on linear light values.
pub fn over_linear(dst: &mut Pixmap, src: &Pixmap, blend: usize, opacity: f32) {
    use std::sync::OnceLock;
    static T: OnceLock<([f32; 256], Vec<u8>)> = OnceLock::new();
    let (lin, srgb) = T.get_or_init(|| {
        let f = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        let g = |v: f32| if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (std::array::from_fn(|i| f(i as f32 / 255.0)), (0..=8192).map(|i| (g(i as f32 / 8192.0) * 255.0 + 0.5) as u8).collect())
    });
    let mode = |b: f32, f: f32| match blend {
        1 => b * f, 2 => b + f - b * f, 3 => if b <= 0.5 { 2.0 * b * f } else { 1.0 - 2.0 * (1.0 - b) * (1.0 - f) }, 4 => (b + f).min(1.0),
        5 => if f <= 0.5 { b - (1.0 - 2.0 * f) * b * (1.0 - b) } else { b + (2.0 * f - 1.0) * (if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() } - b) },
        6 => if b <= 0.0 { 0.0 } else if f >= 1.0 { 1.0 } else { (b / (1.0 - f)).min(1.0) }, 7 => (b - f).abs(),
        8 => b.min(f), 9 => b.max(f),
        10 => if b >= 1.0 { 1.0 } else if f <= 0.0 { 0.0 } else { 1.0 - ((1.0 - b) / f).min(1.0) },
        11 => if f <= 0.5 { 2.0 * b * f } else { 1.0 - 2.0 * (1.0 - b) * (1.0 - f) },
        12 => b + f - 2.0 * b * f,
        _ => f,
    };
    // Hue, saturation, colour and luminosity mix the three channels together (as in the W3C
    // compositing rules).
    fn lum(c: [f32; 3]) -> f32 { 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2] }
    fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
        let d = l - lum(c);
        let c = c.map(|x| x + d);
        let (l, n, x) = (lum(c), c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
        c.map(|v| if n < 0.0 { l + (v - l) * l / (l - n).max(1e-6) } else if x > 1.0 { l + (v - l) * (1.0 - l) / (x - l).max(1e-6) } else { v })
    }
    fn sat(c: [f32; 3]) -> f32 { c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]) }
    fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
        let (n, x) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
        if x - n <= 1e-6 { return [0.0; 3] }
        c.map(|v| (v - n) * s / (x - n))
    }
    let whole = |b: [f32; 3], f: [f32; 3]| match blend {
        13 => set_lum(set_sat(f, sat(b)), lum(b)),
        14 => set_lum(set_sat(b, sat(f)), lum(b)),
        15 => set_lum(f, lum(b)),
        _ => set_lum(b, lum(f)),
    };
    let w = dst.width() as usize * 4;
    if src.width() as usize * 4 != w { return }
    dst.data_mut().par_chunks_mut(w).zip(src.data().par_chunks(w)).for_each(|(d, s)| for (d, s) in d.chunks_exact_mut(4).zip(s.chunks_exact(4)) {
        if s[3] == 0 { continue }
        if blend == 0 && s[3] == 255 && opacity >= 1.0 { d.copy_from_slice(s); continue }
        let (sa, da) = (s[3] as f32 / 255.0 * opacity, d[3] as f32 / 255.0);
        let a = sa + da - sa * da;
        let un = |c: u8, a: u8| lin[if a == 0 { 0 } else { ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as usize }];
        let (fs, bs): ([f32; 3], [f32; 3]) = (std::array::from_fn(|k| un(s[k], s[3])), std::array::from_fn(|k| un(d[k], d[3])));
        let mixed = if blend >= 13 { whole(bs, fs) } else { std::array::from_fn(|k| mode(bs[k], fs[k])) };
        for k in 0..3 {
            let (f, b) = (fs[k], bs[k]);
            let c = ((1.0 - sa) * da * b + (1.0 - da) * sa * f + sa * da * mixed[k]) / a.max(1e-5);
            d[k] = (srgb[(c.clamp(0.0, 1.0) * 8192.0) as usize] as f32 * a + 0.5) as u8;
        }
        d[3] = (a * 255.0 + 0.5) as u8;
    });
}
fn over(dst: &mut Pixmap, src: &Pixmap, mode: BlendMode, opacity: f32) {
    let paint = PixmapPaint { opacity, blend_mode: mode, quality: FilterQuality::Nearest };
    dst.draw_pixmap(0, 0, src.as_ref(), &paint, Transform::identity(), None);
}
/// The image's alpha filled with one colour.
/// Smallest rectangle holding every visible pixel, grown by `margin` and kept inside the image.
fn content(p: &Pixmap, margin: u32) -> Option<tiny_skia::IntRect> {
    let w = p.width() as usize;
    let rows: Vec<Option<(usize, usize)>> = p.data().par_chunks_exact(w * 4).map(|row| {
        let first = row.chunks_exact(4).position(|c| c[3] != 0)?;
        Some((first, w - 1 - row.chunks_exact(4).rev().position(|c| c[3] != 0)?))
    }).collect();
    let y0 = rows.iter().position(|r| r.is_some())?;
    let y1 = rows.iter().rposition(|r| r.is_some())?;
    let (x0, x1) = rows.iter().flatten().fold((usize::MAX, 0), |(a, b), r| (a.min(r.0), b.max(r.1)));
    let m = margin as usize;
    let (x0, y0) = (x0.saturating_sub(m), y0.saturating_sub(m));
    let (x1, y1) = ((x1 + m).min(w - 1), (y1 + m).min(p.height() as usize - 1));
    tiny_skia::IntRect::from_xywh(x0 as i32, y0 as i32, (x1 - x0 + 1) as u32, (y1 - y0 + 1) as u32)
}
/// The part of `p` inside `r`, and where it sits.
fn crop(p: &Pixmap, r: tiny_skia::IntRect) -> (Pixmap, f32, f32) {
    let full = r.x() == 0 && r.y() == 0 && r.width() == p.width() && r.height() == p.height();
    let c = if full { p.clone() } else { p.clone_rect(r).unwrap_or_else(|| p.clone()) };
    (c, r.x() as f32, r.y() as f32)
}

fn silhouette(src: &Pixmap, r: f32, g: f32, b: f32) -> Pixmap {
    let mut p = src.clone();
    rows(&mut p, |_, _, o| for (i, c) in [r, g, b].into_iter().enumerate() { o[i] = (c.clamp(0.0, 1.0) * o[3] as f32) as u8 });
    p
}

/// The noise texture over the canvas `[x0, y0, x1, y1)` of a `w` × `h` picture, worked out
/// every `k` pixels (1: every pixel) and smoothly filled in between.
pub(crate) fn noise_cpu(w: u32, h: u32, canvas: [u32; 4], k: u32, v: &[f32], s: f32, org: [f32; 2]) -> Pixmap {
    let [x0, y0, x1, y1] = canvas;
    let mut p = blank(w, h);
    let at = |x: f32, y: f32| fbm((x - org[0]) / (v[0] * s), (y - org[1]) / (v[0] * s), v[1]);
    let grid: Option<(Vec<f32>, u32)> = (k > 1).then(|| {
        let gw = (x1 - x0) / k + 2;
        let gh = (y1 - y0) / k + 2;
        let mut g = vec![0.0f32; (gw * gh) as usize];
        g.par_chunks_mut(gw as usize).enumerate().for_each(|(j, row)| for (i, o) in row.iter_mut().enumerate() { *o = at((x0 + i as u32 * k) as f32, (y0 + j as u32 * k) as f32) });
        (g, gw)
    });
    rows(&mut p, |x, y, o| {
        if x < x0 || y < y0 || x >= x1 || y >= y1 { return }
        let t = match &grid {
            None => at(x as f32, y as f32),
            Some((g, gw)) => {
                let (i, j) = ((x - x0) / k, (y - y0) / k);
                let (tx, ty) = (((x - x0) % k) as f32 / k as f32, ((y - y0) % k) as f32 / k as f32);
                let q = |i: u32, j: u32| g[(j * gw + i) as usize];
                let a = q(i, j) + (q(i + 1, j) - q(i, j)) * tx;
                let b = q(i, j + 1) + (q(i + 1, j + 1) - q(i, j + 1)) * tx;
                a + (b - a) * ty
            }
        };
        let t = ((t - 0.5) * v[2] + 0.5).clamp(0.0, 1.0);
        o.copy_from_slice(&[(t * 255.0) as u8; 4]);
    });
    p
}

/// A filter on the graphics card when effects are set to it and it can, on the CPU otherwise.
fn apply(kind: Kind, src: &Pixmap, v: &[f32], s: f32, org: [f32; 2]) -> Pixmap {
    if let Some(p) = crate::gpu_fx::active().and_then(|g| g.filter(kind, src, v, s, org)) { return p }
    filter(kind, src, v, s, org)
}
pub(crate) fn filter(kind: Kind, src: &Pixmap, v: &[f32], s: f32, org: [f32; 2]) -> Pixmap {
    let (w, h) = (src.width() as f32, src.height() as f32);
    let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    match kind {
        Hsv => map(src, |c| {
            let [hh, ss, vv] = hsv(c);
            from_hsv([(hh + v[0] / 360.0).rem_euclid(1.0), (ss * v[1] / 100.0).min(1.0), vv * v[2] / 100.0])
        }),
        Balance => map(src, |c| std::array::from_fn(|i| {
            let k = v[i] / 100.0;
            // strongest in the mid-tones, so black and white stay put
            c[i] + k * 2.0 * c[i] * (1.0 - c[i]) + k * 0.15
        })),
        BrightContrast => map(src, |c| c.map(|x| {
            let k = v[1] / 100.0;
            let k = if k >= 0.0 { 1.0 + 3.0 * k } else { 1.0 + k };
            (x - 0.5) * k + 0.5 + v[0] / 100.0
        })),
        Invert => map(src, |c| c.map(|x| x + (1.0 - 2.0 * x) * v[0] / 100.0)),
        Levels => map(src, |c| c.map(|x| ((x - v[0]) / (v[1] - v[0]).max(1e-3)).clamp(0.0, 1.0).powf(1.0 / v[2]))),
        Tint => map(src, |c| {
            let l = luma(c);
            std::array::from_fn(|i| c[i] + (v[i] + (1.0 - v[i]) * l * l - c[i]) * v[3] / 100.0)
        }),
        Posterize => map(src, |c| { let n = v[0].round() - 1.0; c.map(|x| (x * n).round() / n) }),
        Gaussian => blur(src, v[0] * s),
        Directional => {
            let len = v[0] * s;
            let n = len.ceil().clamp(1.0, 64.0) as i32;
            let (dy, dx) = v[1].to_radians().sin_cos();
            let mut p = blank(src.width(), src.height());
            rows(&mut p, |x, y, o| {
                let mut sum = [0.0f32; 4];
                for i in 0..n {
                    let t = ((i as f32 + 0.5) / n as f32 - 0.5) * len;
                    let c = bilinear(src, x as f32 + dx * t, y as f32 + dy * t);
                    for k in 0..4 { sum[k] += c[k] as f32 }
                }
                for k in 0..4 { o[k] = (sum[k] / n as f32 + 0.5) as u8 }
            });
            p
        }
        Glow => {
            // What is bright enough to glow: by the colour's value (its strongest channel), so
            // saturated colours glow as well as white, with a soft knee at the threshold.
            let mut bright = src.clone();
            let t = v[0] / 100.0;
            rows(&mut bright, |_, _, o| {
                let l = o[0].max(o[1]).max(o[2]) as f32 / 255.0;
                let k = ((l - t) / (1.0 - t).max(0.01)).clamp(0.0, 1.0);
                let k = k * k * (3.0 - 2.0 * k);
                for c in o { *c = (*c as f32 * k) as u8 }
            });
            let glow = bloom(&bright, v[1] * s);
            let k = v[2] / 100.0;
            let mut p = src.clone();
            // Added light, which also raises alpha so the glow reaches past the drawing.
            p.data_mut().par_chunks_mut(16384).zip(glow.par_chunks(16384)).for_each(|(o, g)| for (o, g) in o.chunks_exact_mut(4).zip(g.chunks_exact(4)) {
                for i in 0..4 { o[i] = (o[i] as f32 + g[i] * k).min(255.0) as u8 }
                o[3] = o[3].max(o[0].max(o[1]).max(o[2]));
            });
            p
        }
        Sharpen => {
            let b = blur(src, (v[1] * s).max(0.8));
            let k = v[0] / 100.0;
            let mut p = src.clone();
            zip(&mut p, &b, |o, g| for i in 0..3 {
                let x = o[i] as f32 + (o[i] as f32 - g[i] as f32) * k;
                o[i] = x.clamp(0.0, o[3] as f32) as u8
            });
            p
        }
        Chromatic => {
            let (dy, dx) = v[1].to_radians().sin_cos();
            let (dx, dy) = (dx * v[0] * s, dy * v[0] * s);
            let mut p = blank(src.width(), src.height());
            rows(&mut p, |x, y, o| {
                let (x, y) = (x as f32, y as f32);
                let (r, g, b) = (bilinear(src, x + dx, y + dy), bilinear(src, x, y), bilinear(src, x - dx, y - dy));
                o.copy_from_slice(&[r[0], g[1], b[2], r[3].max(g[3]).max(b[3])]);
            });
            p
        }
        Wave => {
            let k = std::f32::consts::TAU / (v[1] * s).max(1.0);
            let a = v[0] * s;
            warp(src, |x, y| (x + a * ((y - org[1]) * k + v[2]).sin(), y + a * ((x - org[0]) * k + v[2]).cos() * 0.5))
        }
        Pixelate => {
            let n = (v[0] * s).max(1.0);
            let mut p = blank(src.width(), src.height());
            rows(&mut p, |x, y, o| {
                let u = ((((x as f32 - org[0]) / n).floor() + 0.5) * n + org[0]).clamp(0.0, w - 1.0) as u32;
                let t = ((((y as f32 - org[1]) / n).floor() + 0.5) * n + org[1]).clamp(0.0, h - 1.0) as u32;
                let k = ((t * src.width() + u) * 4) as usize;
                o.copy_from_slice(&src.data()[k..k + 4]);
            });
            p
        }
        Turbulence => {
            let (a, k) = (v[0] * s * 2.0, 1.0 / (v[1] * s).max(1.0));
            warp(src, |x, y| { let (u, t) = ((x - org[0]) * k, (y - org[1]) * k); (x + a * (fbm(u, t, v[2]) - 0.5), y + a * (fbm(u, t, v[2] + 41.0) - 0.5)) })
        }
        LumaKey | ChromaKey => {
            let mut p = src.clone();
            rows(&mut p, |_, _, o| {
                if o[3] == 0 { return }
                let a = o[3] as f32;
                let c = [o[0] as f32 / a, o[1] as f32 / a, o[2] as f32 / a];
                let k = if kind == LumaKey { (luma(c) - v[0]) / (v[1] - v[0]).max(1e-3) } else {
                    let d = ((c[0] - v[0]).powi(2) + (c[1] - v[1]).powi(2) + (c[2] - v[2]).powi(2)).sqrt();
                    (d - v[3]) / 0.1
                };
                for c in o { *c = (*c as f32 * k.clamp(0.0, 1.0)) as u8 }
            });
            p
        }
        Outline => {
            // Sum of shifted silhouettes: a round dilation, cheap for drawing-sized outlines.
            // Only the part of the picture that has something in it is shifted around: a
            // transparent border of 2 pixels keeps the bilinear edges exactly as they were.
            let mut p = blank(src.width(), src.height());
            let Some(bounds) = content(src, 2) else { return p };
            let (sil, ox, oy) = crop(&silhouette(src, v[1], v[2], v[3]), bounds);
            let r = v[0] * s;
            for ring in [r, r * 0.5] {
                let n = (ring * 2.0).ceil().clamp(8.0, 32.0) as i32;
                for i in 0..n {
                    let a = i as f32 / n as f32 * std::f32::consts::TAU;
                    let t = Transform::from_translate(ox + a.cos() * ring, oy + a.sin() * ring);
                    let q = PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() };
                    p.draw_pixmap(0, 0, sil.as_ref(), &q, t, None);
                }
            }
            over(&mut p, src, BlendMode::SourceOver, 1.0);
            p
        }
        Shadow => {
            // Blurred over the drawn part only, with room for the blur to spread (three box
            // passes of radius r): the same shadow, without blurring empty space.
            let mut p = blank(src.width(), src.height());
            let sigma = v[2] * s;
            let r = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).round().max(0.0) as u32;
            let Some(bounds) = content(src, 3 * r + 2) else { return p };
            let (sil, ox, oy) = crop(&silhouette(src, 0.0, 0.0, 0.0), bounds);
            let sh = blur(&sil, sigma);
            let q = PixmapPaint { opacity: v[3] / 100.0, quality: FilterQuality::Bilinear, ..Default::default() };
            p.draw_pixmap(0, 0, sh.as_ref(), &q, Transform::from_translate(ox + v[0] * s, oy + v[1] * s), None);
            over(&mut p, src, BlendMode::SourceOver, 1.0);
            p
        }
        Kind::Transform => {
            let k = v[3] / 100.0;
            let m = crate::model::Mat::translate(w / 2.0 + v[0] * s, h / 2.0 + v[1] * s)
                .mul(crate::model::Mat::rotate(v[2])).mul(crate::model::Mat::scale(k))
                .mul(crate::model::Mat::translate(-w / 2.0, -h / 2.0));
            let mut p = blank(src.width(), src.height());
            let q = PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() };
            if k.abs() > 1e-4 { p.draw_pixmap(0, 0, src.as_ref(), &q, m.skia(), None) }
            p
        }
        Flip => {
            let (fx, fy) = (v[0] >= 0.5, v[1] >= 0.5);
            let mut p = blank(src.width(), src.height());
            rows(&mut p, |x, y, o| {
                let x = if fx { src.width() - 1 - x } else { x };
                let y = if fy { src.height() - 1 - y } else { y };
                let k = ((y * src.width() + x) * 4) as usize;
                o.copy_from_slice(&src.data()[k..k + 4]);
            });
            p
        }
        _ => src.clone(),
    }
}

/// Bloom as Blender and games make it: the bright part halved in size again and again, then
/// built back up, each size adding a softer, wider halo. One wide blur alone would spread a thin
/// line's light so thin it vanishes; and the wide halos cost little, being made small.
fn bloom(bright: &Pixmap, r: f32) -> Vec<f32> {
    struct Img { w: usize, h: usize, d: Vec<f32> }
    let base = Img { w: bright.width() as usize, h: bright.height() as usize, d: bright.data().iter().map(|&b| b as f32).collect() };
    if r < 0.5 { return base.d }
    // Halved in each direction, each pixel the average of four.
    let half = |p: &Img| -> Img {
        let (w, h) = (p.w.div_ceil(2), p.h.div_ceil(2));
        let mut d = vec![0.0f32; w * h * 4];
        d.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| for x in 0..w { for c in 0..4 {
            let mut s = 0.0;
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (sx, sy) = (2 * x + dx, 2 * y + dy);
                if sx < p.w && sy < p.h { s += p.d[(sy * p.w + sx) * 4 + c] }
            }
            row[x * 4 + c] = s * 0.25;
        } });
        Img { w, h, d }
    };
    // A small soft blur, 1 2 1 each way.
    let tent = |p: &Img| -> Vec<f32> {
        let (w, h) = (p.w, p.h);
        let get = |d: &[f32], x: isize, y: isize, c: usize| if x < 0 || y < 0 || x >= w as isize || y >= h as isize { 0.0 } else { d[(y as usize * w + x as usize) * 4 + c] };
        let mut a = vec![0.0f32; w * h * 4];
        a.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| for x in 0..w { for c in 0..4 {
            let (x, yy) = (x as isize, y as isize);
            row[x as usize * 4 + c] = (get(&p.d, x - 1, yy, c) + 2.0 * get(&p.d, x, yy, c) + get(&p.d, x + 1, yy, c)) * 0.25;
        } });
        let mut b = vec![0.0f32; w * h * 4];
        b.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| for x in 0..w { for c in 0..4 {
            let (xx, y) = (x as isize, y as isize);
            row[x * 4 + c] = (get(&a, xx, y - 1, c) + 2.0 * get(&a, xx, y, c) + get(&a, xx, y + 1, c)) * 0.25;
        } });
        b
    };
    // Back up to `w` × `h`, smoothly.
    let up = |p: &Img, w: usize, h: usize| -> Vec<f32> {
        let mut d = vec![0.0f32; w * h * 4];
        let get = |x: isize, y: isize, c: usize| if x < 0 || y < 0 || x >= p.w as isize || y >= p.h as isize { 0.0 } else { p.d[(y as usize * p.w + x as usize) * 4 + c] };
        d.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| for x in 0..w {
            let (u, v) = ((x as f32 + 0.5) * 0.5 - 0.5, (y as f32 + 0.5) * 0.5 - 0.5);
            let (i, j) = (u.floor(), v.floor());
            let (tx, ty) = (u - i, v - j);
            let (i, j) = (i as isize, j as isize);
            for c in 0..4 {
                let a = get(i, j, c) + (get(i + 1, j, c) - get(i, j, c)) * tx;
                let b = get(i, j + 1, c) + (get(i + 1, j + 1, c) - get(i, j + 1, c)) * tx;
                row[x * 4 + c] = a + (b - a) * ty;
            }
        });
        d
    };
    let n = (r.log2().round().max(1.0) as usize).min(10);
    let mut levels = vec![base];
    for _ in 0..n {
        let l = levels.last().unwrap();
        if l.w < 2 && l.h < 2 { break }
        let next = half(l);
        levels.push(next);
    }
    let count = levels.len() as f32;
    let last = levels.last().unwrap();
    let mut acc = Img { w: last.w, h: last.h, d: tent(last) };
    for i in (0..levels.len() - 1).rev() {
        let l = &levels[i];
        let mut d = up(&acc, l.w, l.h);
        let own = tent(l);
        d.par_chunks_mut(16384).zip(own.par_chunks(16384)).for_each(|(d, o)| for (d, o) in d.iter_mut().zip(o) { *d += *o });
        acc = Img { w: l.w, h: l.h, d };
    }
    let k = 3.4 / count * 1.6;
    acc.d.par_chunks_mut(16384).for_each(|d| for x in d { *x *= k });
    acc.d
}

fn fbm(x: f32, y: f32, seed: f32) -> f32 {
    fn lattice(i: i32, j: i32, s: i32) -> f32 {
        let mut n = (i as u32).wrapping_mul(0x9E37_79B1) ^ (j as u32).wrapping_mul(0x85EB_CA77) ^ (s as u32).wrapping_mul(0xC2B2_AE3D);
        n = (n ^ (n >> 15)).wrapping_mul(0x2C1B_3C6D);
        n = (n ^ (n >> 12)).wrapping_mul(0x297A_2D39);
        (n ^ (n >> 15)) as f32 / u32::MAX as f32
    }
    let one = |x: f32, y: f32, s: i32| {
        let (i, j) = (x.floor(), y.floor());
        let (tx, ty) = (x - i, y - j);
        let (tx, ty) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
        let (i, j) = (i as i32, j as i32);
        let a = lattice(i, j, s) + (lattice(i + 1, j, s) - lattice(i, j, s)) * tx;
        let b = lattice(i, j + 1, s) + (lattice(i + 1, j + 1, s) - lattice(i, j + 1, s)) * tx;
        a + (b - a) * ty
    };
    // Blend between seeds so an animated seed evolves smoothly.
    let at = |s: i32| (one(x, y, s) + 0.5 * one(x * 2.0, y * 2.0, s + 7) + 0.25 * one(x * 4.0, y * 4.0, s + 13)) / 1.75;
    let f = seed.fract();
    let a = at(seed.floor() as i32);
    if f == 0.0 { a } else { a + (at(seed.floor() as i32 + 1) - a) * f }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Outline and shadow as they were before they were limited to the drawn part.
    fn full_frame(kind: Kind, src: &Pixmap, v: &[f32], s: f32) -> Pixmap {
        let mut p = blank(src.width(), src.height());
        if kind == Outline {
            let sil = silhouette(src, v[1], v[2], v[3]);
            let r = v[0] * s;
            for ring in [r, r * 0.5] {
                let n = (ring * 2.0).ceil().clamp(8.0, 32.0) as i32;
                for i in 0..n {
                    let a = i as f32 / n as f32 * std::f32::consts::TAU;
                    let q = PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() };
                    p.draw_pixmap(0, 0, sil.as_ref(), &q, Transform::from_translate(a.cos() * ring, a.sin() * ring), None);
                }
            }
        } else {
            let sh = blur(&silhouette(src, 0.0, 0.0, 0.0), v[2] * s);
            let q = PixmapPaint { opacity: v[3] / 100.0, quality: FilterQuality::Bilinear, ..Default::default() };
            p.draw_pixmap(0, 0, sh.as_ref(), &q, Transform::from_translate(v[0] * s, v[1] * s), None);
        }
        over(&mut p, src, BlendMode::SourceOver, 1.0);
        p
    }
    #[test]
    fn outline_and_shadow_only_work_where_there_is_a_drawing_and_look_the_same() {
        let shape = |cx: f32, cy: f32, r: f32| {
            let mut p = blank(320, 200);
            let mut paint = tiny_skia::Paint::default();
            paint.set_color_rgba8(200, 120, 40, 230);
            paint.anti_alias = true;
            if let Some(c) = tiny_skia::PathBuilder::from_circle(cx, cy, r) { p.fill_path(&c, &paint, tiny_skia::FillRule::Winding, Transform::identity(), None) }
            p
        };
        for src in [shape(160.0, 100.0, 30.0), shape(8.0, 190.0, 25.0), shape(300.0, 10.0, 4.0), blank(320, 200)] {
            for (kind, v, s) in [(Outline, vec![6.0, 0.1, 0.2, 0.9], 1.0), (Outline, vec![2.3, 1.0, 0.0, 0.0], 0.5), (Outline, vec![40.0, 0.0, 0.0, 0.0], 1.0),
                                 (Shadow, vec![12.0, 12.0, 10.0, 60.0], 1.0), (Shadow, vec![-30.0, 5.5, 25.0, 100.0], 1.0), (Shadow, vec![3.0, 3.0, 0.0, 50.0], 1.0)] {
                let (a, b) = (filter(kind, &src, &v, s, [0.0; 2]), full_frame(kind, &src, &v, s));
                let worst = a.data().iter().zip(b.data()).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
                assert!(worst <= 1, "{kind:?} {v:?}: differs by {worst}");
            }
        }
    }
    #[test]
    fn bloom_glows_around_bright_colours_not_around_black() {
        let around = |col: [u8; 4]| {
            let mut src = blank(64, 64);
            for y in 28..36 { for x in 28..36 { let i = (y * 64 + x) * 4; src.data_mut()[i..i + 4].copy_from_slice(&col) } }
            let v: Vec<f32> = Glow.spec().params.iter().map(|p| p.1).collect();
            let out = filter(Glow, &src, &v, 1.0, [0.0; 2]);
            out.data()[(32 * 64 + 40) * 4..][..4].to_vec()
        };
        let white = around([255, 255, 255, 255]);
        assert!(white[3] > 30, "white");
        let red = around([255, 0, 0, 255]);
        assert!(red[0] > 30 && red[1] == 0, "a saturated red glows too: {red:?}");
        assert_eq!(around([0, 0, 0, 255]), [0, 0, 0, 0], "black does not");
    }
    #[test]
    fn filters_worked_on_the_drawn_part_give_the_same_picture() {
        // A small drawing far inside a large picture.
        let mut src = blank(300, 200);
        for y in 80..110 { for x in 120..150 { let i = (y * 300 + x) * 4; src.data_mut()[i..i + 4].copy_from_slice(&[200, (x * 3) as u8, (y * 2) as u8, 255]) } }
        let layer = |_| blank(1, 1);
        let g = Graph::new();
        let c = Ctx { graph: &g, layer: &layer, group: &|_| 1.0, w: 300, h: 200, scale: 1.0, frame: 0.0, linear: false, origin: [13.0, 7.0], memo: HashMap::new(), layer_key: &|o| o as u64, store: None, keys: HashMap::new(), skins: None };
        for k in [Hsv, Invert, Levels, Gaussian, Sharpen, Directional, Chromatic, Wave, Turbulence, Pixelate, Outline, Shadow, Kind::Transform] {
            let v: Vec<f32> = k.spec().params.iter().map(|p| p.1).collect();
            let whole = filter(k, &src, &v, 1.0, c.origin);
            let part = c.local(k, &src, &v, 1.0);
            assert!(whole.data() == part.data(), "{k:?}");
        }
        // Bloom is built on halved pictures: where they start moves it by a hair at most.
        let v: Vec<f32> = Glow.spec().params.iter().map(|p| p.1).collect();
        let (whole, part) = (filter(Glow, &src, &v, 1.0, c.origin), c.local(Glow, &src, &v, 1.0));
        let most = whole.data().iter().zip(part.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(most <= 24, "bloom: {most}");
        assert_eq!(c.local(Gaussian, &blank(300, 200), &[5.0], 1.0).data(), blank(300, 200).data(), "nothing to blur");
    }
    #[test]
    fn kept_pictures_are_found_by_what_they_show() {
        let g = two();
        let drawn = std::cell::Cell::new(0);
        let layer = |o: u32| { drawn.set(drawn.get() + 1); let mut p = blank(32, 32); p.fill(if o == 10 { tiny_skia::Color::from_rgba8(128, 128, 128, 255) } else { tiny_skia::Color::from_rgba8(255, 0, 0, 255) }); p };
        let store = Mutex::new(Store::default());
        let run = |g: &Graph, key: &dyn Fn(u32) -> u64| {
            let mut c = Ctx { graph: g, layer: &layer, group: &|_| 1.0, w: 32, h: 32, scale: 1.0, frame: 0.0, linear: false, origin: [0.0; 2], memo: HashMap::new(), layer_key: key, store: Some(&store), keys: HashMap::new(), skins: None };
            let k = c.output_key();
            (c.output(), k)
        };
        let (a, ka) = run(&g, &|o| o as u64);
        assert_eq!(drawn.get(), 2);
        let (b, kb) = run(&g, &|o| o as u64);
        assert_eq!(drawn.get(), 2, "nothing drawn again");
        assert_eq!((a.data(), ka), (b.data(), kb));
        // One layer shows something else: it alone is drawn again.
        let (_, kc) = run(&g, &|o| if o == 20 { 99 } else { o as u64 });
        assert_eq!(drawn.get(), 3);
        assert_ne!(kc, ka);
        // A changed setting changes what the output shows.
        let mut g2 = g.clone();
        g2.set_blend(20, 4);
        let (_, kd) = run(&g2, &|o| o as u64);
        assert_ne!(kd, ka);
        assert_eq!(drawn.get(), 3, "the layers were kept");
    }
    #[test]
    fn every_blend_mode_mixes_as_its_name_says() {
        let px = |c: [u8; 4]| { let mut p = blank(1, 1); p.data_mut().copy_from_slice(&c); p };
        let (bg, fg) = ([200, 60, 40, 255], [90, 160, 220, 255]);
        let mix = |mode: usize, linear: bool| {
            let mut d = px(bg);
            if linear { over_linear(&mut d, &px(fg), mode, 1.0) } else { d.draw_pixmap(0, 0, px(fg).as_ref(), &PixmapPaint { blend_mode: BLENDS[mode].1, ..Default::default() }, Transform::identity(), None) }
            let c = d.data();
            [c[0], c[1], c[2]]
        };
        for linear in [false, true] {
            assert_eq!(mix(8, linear), [90, 60, 40], "darken");
            assert_eq!(mix(9, linear), [200, 160, 220], "lighten");
            let all: Vec<[u8; 3]> = (0..BLENDS.len()).map(|m| mix(m, linear)).collect();
            for (i, a) in all.iter().enumerate() { for (j, b) in all.iter().enumerate().skip(i + 1) {
                // Lighten and Screen, Add and Lighten may agree on a colour; the others differ.
                if a == b && ![(2, 9), (4, 9), (2, 4), (6, 9)].contains(&(i, j)) { panic!("{} and {} give the same {a:?} (linear {linear})", BLENDS[i].0, BLENDS[j].0) }
            } }
            // Luminosity keeps the colour underneath and takes the brightness of the one on top.
            let l = mix(16, linear);
            assert!(l[0] > l[1] && l[0] > l[2], "still reddish: {l:?}");
        }
        let listed: Vec<usize> = { let mut v: Vec<usize> = BLEND_GROUPS.iter().flat_map(|g| g.iter().copied()).collect(); v.sort(); v };
        assert_eq!(listed, (0..BLENDS.len()).collect::<Vec<_>>(), "every mode in the lists, once");
    }
    fn two() -> Graph {
        let mut g = Graph::new();
        g.add_layer(10);
        g.add_layer(20);
        g
    }
    fn render(g: &Graph) -> [u8; 4] {
        // layer 10 = opaque grey 128, layer 20 = opaque red
        let layer = |o: u32| { let mut p = blank(32, 32); p.fill(if o == 10 { tiny_skia::Color::from_rgba8(128, 128, 128, 255) } else { tiny_skia::Color::from_rgba8(255, 0, 0, 255) }); p };
        let mut c = Ctx { graph: g, layer: &layer, group: &|_| 1.0, w: 32, h: 32, scale: 1.0, frame: 0.0, linear: false, origin: [0.0; 2], memo: HashMap::new(), layer_key: &|o| o as u64, store: None, keys: HashMap::new(), skins: None };
        let o = c.output();
        o.data()[(16 * 32 + 16) * 4..][..4].try_into().unwrap()
    }
    #[test]
    fn stack_order_and_swap() {
        let mut g = two();
        assert_eq!(g.plain_stack(&|_| true), Some(vec![10, 20]));
        assert_eq!(render(&g), [255, 0, 0, 255]);
        g.swap_layers(10, 20);
        assert_eq!(g.plain_stack(&|_| true), Some(vec![20, 10]));
        assert_eq!(render(&g), [128, 128, 128, 255]);
    }
    #[test]
    fn timeline_blend_reaches_graph_and_back() {
        let mut g = two();
        g.set_blend(20, 1);
        assert_eq!(g.plain_stack(&|_| true), None);
        let p = render(&g);
        assert!((p[0] as i32 - 128).abs() <= 1 && p[1] == 0);
        let l = g.chain(20).unwrap().layer;
        g.set_mode(l, 4);
        assert_eq!(g.blend_of(20), Some(4));
    }
    #[test]
    fn quick_fx_wires_node_and_removal_restores() {
        let mut g = two();
        let n = g.add_fx(20, Invert).unwrap();
        assert_eq!(render(&g), [0, 255, 255, 255]);
        assert_eq!(g.chain(20).unwrap().fx, [n]);
        let m = g.add_fx(20, Gaussian).unwrap();
        assert_eq!(g.chain(20).unwrap().fx, [n, m]);
        // the reverse direction: a node spliced in the editor shows up as a badge
        let l = g.source(m, 0).unwrap();
        let t = g.add(Hsv, [0.0; 2]);
        assert!(g.splice(t, l));
        assert_eq!(g.chain(20).unwrap().fx, [n, t, m]);
        g.node_mut(n).unwrap().muted = true;
        g.node_mut(m).unwrap().params[0].default = 0.0; // a real blur would fade at the 32 px edges
        assert_eq!(render(&g)[0], 255);
        for id in [n, t, m] { g.remove(id) }
        assert_eq!(g.plain_stack(&|_| true), Some(vec![10, 20]));
    }
    #[test]
    fn layers_can_be_taken_out_and_removed() {
        let mut g = two();
        let l = g.chain(10).unwrap().end.unwrap();
        g.unlink(|x| *x == l);
        g.set_blend(10, 2);
        assert_eq!((g.blend_of(10), g.slots(l.to)), (Some(2), 1));
        g.remove_layer(10);
        assert_eq!(g.plain_stack(&|_| true), Some(vec![20]));
    }
    #[test]
    fn cycles_and_type_mismatches_are_refused() {
        let mut g = two();
        let a = g.add_fx(10, Gaussian).unwrap();
        let b = g.add_fx(10, Invert).unwrap();
        assert!(!g.connect(b, 0, a, 0));
        let v = g.add(Value, [0.0; 2]);
        assert!(!g.connect(v, 0, a, 0));
        assert!(g.connect(v, 0, a, 2));
        assert!(!g.connect(a, 0, b, 2));
    }
    #[test]
    fn value_node_drives_parameter() {
        let mut g = two();
        let i = g.add_fx(20, Invert).unwrap();
        let v = g.add(Value, [0.0; 2]);
        g.connect(v, 0, i, 2);
        assert_eq!(render(&g), [255, 0, 0, 255]);
        g.node_mut(v).unwrap().params[0].default = 100.0;
        assert_eq!(render(&g), [0, 255, 255, 255]);
    }
    #[test]
    fn every_filter_keeps_premultiplied_pixels() {
        let mut src = blank(48, 32);
        rows(&mut src, |x, y, o| {
            let a = (x * 5) as u8;
            o.copy_from_slice(&[a, (a as u32 * y / 32) as u8, a / 2, a]);
        });
        for k in ALL {
            if matches!(k.spec().inputs.first(), Some(("Image", _))) {
                let v: Vec<f32> = k.spec().params.iter().map(|p| p.1).collect();
                for s in [0.1, 1.0] {
                    let o = filter(k, &src, &v, s, [0.0; 2]);
                    assert!(o.data().chunks(4).all(|p| p[..3].iter().all(|c| *c <= p[3].saturating_add(1))), "{k:?}");
                }
            }
        }
    }
    #[test]
    fn hsv_roundtrip() {
        for c in [[1.0, 0.0, 0.0], [0.2, 0.6, 0.4], [0.1, 0.1, 0.9]] {
            let r = from_hsv(hsv(c));
            for i in 0..3 { assert!((r[i] - c[i]).abs() < 1e-4, "{c:?} {r:?}") }
        }
    }
    #[test]
    fn linear_blending_is_lighter_than_gamma_blending() {
        let fill = |c: [u8; 4]| { let mut p = blank(4, 4); p.data_mut().chunks_exact_mut(4).for_each(|d| d.copy_from_slice(&c)); p };
        let (white, black) = (fill([255; 4]), fill([0, 0, 0, 255]));
        let mut d = black.clone();
        over_linear(&mut d, &white, 0, 0.5);
        assert!(d.data()[0].abs_diff(188) < 3 && d.data()[3] == 255, "half the light: {:?}", &d.data()[..4]);
        let mut d = fill([100, 150, 200, 255]);
        over_linear(&mut d, &fill([255; 4]), 1, 1.0);
        assert!(d.data()[0].abs_diff(100) < 2 && d.data()[2].abs_diff(200) < 2, "multiplying by white changes nothing");
        let mut d = blank(4, 4);
        over_linear(&mut d, &fill([60, 30, 10, 128]), 0, 1.0);
        assert!(d.data()[0].abs_diff(60) < 2 && d.data()[3] == 128, "over nothing, a layer is unchanged: {:?}", &d.data()[..4]);
    }
}

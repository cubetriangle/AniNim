//! What the commands of addons are given: functions that read and change the scene, the same in
//! Python (`python.rs`) and in Lua (`lua.rs`). A command works on a copy of the scene and is
//! stopped when it runs too long: a mistake in one costs nothing. Frames and drawings count from
//! 1, as on screen.
use crate::curve::{Channel, Easing, Interp};
use crate::loop_tool::STOP;
use crate::model::{ObjKind, Project};
use crate::node_fx::Kind;
use std::path::PathBuf;
use std::sync::Arc;

const MAX_LIST: usize = 100_000;
/// The last frame a command may write to.
const MAX_FRAME: f64 = 100_000.0;

/// What went wrong, and the line it is on (from 1; 0 when it is on none).
#[derive(Clone, Debug, PartialEq)]
pub struct Fault { pub line: usize, pub text: String }
impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { if self.line > 0 { write!(f, "line {}: ", self.line)? } f.write_str(&self.text) }
}
type Res<T> = Result<T, String>;
fn fault<T>(text: impl Into<String>) -> Res<T> { Err(text.into()) }

/// A value going to or coming from a command.
#[derive(Clone, Debug, PartialEq)]
pub enum V { Num(f64), Str(Arc<str>), Bool(bool), Null, List(Vec<V>), Layer(u32), Effect(u32) }
impl V {
    fn kind(&self) -> &'static str {
        match self { V::Num(_) => "a number", V::Str(_) => "text", V::Bool(_) => "true/false", V::Null => "nothing", V::List(_) => "a list", V::Layer(_) => "a layer", V::Effect(_) => "an effect" }
    }
}

/// Every function of `aninim`; the guide in `addons/guide.html` explains each.
pub const BUILT: [&str; 37] = [
    "frame", "first", "last", "fps", "width", "height", "center",
    "selected", "layers", "name", "rename", "kind", "length", "visible", "group", "looped",
    "get", "set", "key", "unkey", "keys", "shift_keys", "channels",
    "cell", "expose", "clear_cells", "drawings", "copy_drawing",
    "effects", "add_effect", "blend", "set_blend",
    "clamp", "mix", "noise", "print", "stop",
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Lang { Python, Lua }
/// The file of an addon, `addon.py` or `addon.lua`.
#[derive(Clone)]
pub struct Script { pub lang: Lang, pub path: PathBuf, pub text: String }
/// What a command is given besides the scene.
#[derive(Clone, Default)]
pub struct Given {
    /// Selected layers (their stage objects), bottom first.
    pub layers: Vec<u32>,
    /// Current frame, from 0.
    pub frame: usize,
    /// The parameters: name, value, and whether it is a box to tick.
    pub params: Vec<(String, f64, bool)>,
    /// The Python to run, for commands written in it.
    pub python: Option<PathBuf>,
}
/// What a command leaves: the changed scene and what it printed.
pub struct Done { pub project: Project, pub said: Vec<String> }

/// The copy of the scene a command works on.
pub struct Scene<'a> { pub p: Project, given: &'a Given, said: Vec<String> }

/// Run a function of an addon's file on a copy of the scene. Nothing is kept when it fails.
pub fn run(s: &Script, func: &str, p: &Project, given: &Given) -> Result<Done, Fault> {
    let go = || {
        let mut scene = Scene { p: p.clone(), given, said: vec![] };
        match s.lang {
            Lang::Lua => crate::lua::run(&s.text, func, &given.params, &mut scene)?,
            Lang::Python => crate::python::run(s, func, given, &mut scene)?,
        }
        Ok(Done { project: scene.p, said: scene.said })
    };
    deep(go)
}
/// In a thread of its own, for a stack deep enough for any script.
pub fn deep<T: Send>(go: impl FnOnce() -> Result<T, Fault> + Send) -> Result<T, Fault> {
    if cfg!(target_arch = "wasm32") { return go() }
    let bad = |text: String| Err(Fault { line: 0, text });
    std::thread::scope(|t| match std::thread::Builder::new().name("addon".into()).stack_size(64 << 20).spawn_scoped(t, go) {
        Ok(h) => h.join().unwrap_or_else(|_| bad("the command failed inside the app".into())),
        Err(e) => bad(format!("the command could not start: {e}")),
    })
}

impl Scene<'_> {
    /// A line for the window of the command.
    pub fn say(&mut self, s: &str) { if self.said.len() < 200 { self.said.push(s.chars().take(2000).collect()) } }
    /// One of `BUILT`, but `print` and `stop`, which each language does its own way.
    pub fn call(&mut self, n: &str, a: Vec<V>) -> Res<V> {
        let count = |lo: usize, hi: usize| if a.len() < lo || a.len() > hi { fault(format!("{n} takes {} value(s), {} given", if lo == hi { lo.to_string() } else { format!("{lo} to {hi}") }, a.len())) } else { Ok(()) };
        let num = |i: usize| match a.get(i) { Some(V::Num(x)) if x.is_finite() => Ok(*x), Some(V::Num(_)) => fault(format!("{n}: this number has no value (a division by zero?)")), Some(v) => fault(format!("{n}: a number expected, {} found", v.kind())), None => fault(format!("{n}: a number is missing")) };
        let words = |i: usize| match a.get(i) { Some(V::Str(s)) => Ok(s.clone()), Some(v) => fault(format!("{n}: text expected, {} found", v.kind())), None => fault(format!("{n}: text is missing")) };
        // A frame as the user counts it, given back from 0.
        let frame = |i: usize| { let f = num(i)?; if (1.0..=MAX_FRAME).contains(&f) { Ok(f - 1.0) } else { fault(format!("{n}: frame {f} is not between 1 and {MAX_FRAME}")) } };
        let layer = |i: usize| match a.get(i) { Some(V::Layer(o)) => Ok(*o), Some(v) => fault(format!("{n}: a layer expected, {} found", v.kind())), None => fault(format!("{n}: a layer is missing")) };
        Ok(match n {
            "clamp" => { count(3, 3)?; V::Num(num(0)?.max(num(1)?).min(num(2)?)) }
            "mix" => { count(3, 3)?; let (x, y, t) = (num(0)?, num(1)?, num(2)?); V::Num(x + (y - x) * t) }
            "noise" => {
                count(1, 2)?;
                let (x, s) = (num(0)?, if a.len() > 1 { num(1)? } else { 0.0 });
                let at = |i: f64| hash((i as i64 as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ s.to_bits().rotate_left(17)) * 2.0 - 1.0;
                let (i, t) = (x.floor(), x - x.floor());
                let t = t * t * (3.0 - 2.0 * t);
                V::Num(at(i) + (at(i + 1.0) - at(i)) * t)
            }
            "frame" => { count(0, 0)?; V::Num(self.given.frame as f64 + 1.0) }
            "first" => { count(0, 0)?; V::Num(self.p.play_range().0 as f64 + 1.0) }
            "last" => { count(0, 0)?; V::Num(self.p.play_range().1 as f64 + 1.0) }
            "fps" => { count(0, 0)?; V::Num(self.p.fps as f64) }
            "width" => { count(0, 0)?; V::Num(self.p.width as f64) }
            "height" => { count(0, 0)?; V::Num(self.p.height as f64) }

            "selected" => { count(0, 0)?; return Ok(V::List(self.given.layers.iter().filter(|o| self.p.object(**o).is_some()).map(|o| V::Layer(*o)).collect())) }
            "layers" => { count(0, 0)?; return Ok(V::List(self.p.columns.iter().map(|c| V::Layer(c.obj)).collect())) }
            "center" => { count(0, 0)?; return Ok(V::List(vec![V::Num(self.p.width as f64 / 2.0), V::Num(self.p.height as f64 / 2.0)])) }
            "name" => {
                count(1, 1)?;
                V::Str(match &a[0] { V::Layer(o) => self.p.name_of(*o).into(), V::Effect(e) => self.p.graph.node(*e).map_or("?", |n| n.kind.spec().name).into(), v => return fault(format!("name of {}", v.kind())) })
            }
            "rename" => { count(2, 2)?; let (o, t) = (layer(0)?, words(1)?); if let Some(o) = self.p.object_mut(o) { o.name = t.chars().take(200).collect() } V::Null }
            "kind" => { count(1, 1)?; let c = self.column(layer(0)?, n)?; let c = &self.p.columns[c]; V::Str(if c.clip.is_some() { "Video" } else { self.p.levels.get(&c.level).map_or("?", |v| v.kind.name()) }.into()) }
            "visible" => { count(1, 1)?; let c = self.column(layer(0)?, n)?; V::Bool(self.p.columns[c].visible) }
            "length" => { count(1, 1)?; let c = self.column(layer(0)?, n)?; V::Num(self.p.columns[c].len() as f64) }
            "group" => {
                count(1, 1)?;
                let o = layer(0)?;
                let c = self.column(o, n)?;
                match self.p.columns[c].group.and_then(|g| self.p.object(g)) { Some(g) => V::Str(g.name.as_str().into()), None => V::Null }
            }

            "channels" => { count(1, 1)?; let v = self.all(&a[0], n)?.iter().map(|c| V::Str(c.name.as_str().into())).collect(); return Ok(V::List(v)) }
            "get" => { count(2, 3)?; let c = words(1)?; let f = if a.len() > 2 { frame(2)? } else { self.given.frame as f64 }; V::Num(self.channel(&a[0], &c, n)?.eval(f as f32) as f64) }
            // The value a channel has where it is not animated.
            "set" => { count(3, 3)?; let (c, v) = (words(1)?, num(2)? as f32); let c = self.channel(&a[0], &c, n)?; if c.locked { return fault(format!("{} is locked", c.name)) } c.default = v.clamp(c.min, c.max); V::Null }
            "key" => {
                count(4, 6)?;
                let (c, f, v) = (words(1)?, frame(2)? as f32, num(3)? as f32);
                let how = if a.len() > 4 { Some(interp(&words(4)?)?) } else { None };
                let ease = if a.len() > 5 { Some(match &*words(5)? { "in" => Easing::In, "out" => Easing::Out, "in_out" => Easing::InOut, x => return fault(format!("{x}: the easing is in, out or in_out")) }) } else { None };
                let c = self.channel(&a[0], &c, n)?;
                if c.locked { return fault(format!("{} is locked", c.name)) }
                if c.keys.len() >= MAX_LIST { return fault("too many keys on this channel") }
                let id = c.set_key(f, v.clamp(c.min, c.max));
                if let Some(k) = c.key_mut(id) { if let Some(h) = how { k.interp = h } if let Some(e) = ease { k.easing = e } }
                V::Null
            }
            "unkey" => {
                count(4, 4)?;
                let (c, x, y) = (words(1)?, frame(2)? as f32, frame(3)? as f32);
                let c = self.channel(&a[0], &c, n)?;
                if c.locked { return fault(format!("{} is locked", c.name)) }
                c.keys.retain(|k| k.frame < x - 0.01 || k.frame > y + 0.01);
                c.refresh();
                V::Null
            }
            // All the keys of a channel, earlier or later, with their curves.
            "shift_keys" => {
                count(3, 3)?;
                let (c, d) = (words(1)?, num(2)? as f32);
                let c = self.channel(&a[0], &c, n)?;
                if c.keys.is_empty() || d == 0.0 { return Ok(V::Null) }
                if c.locked { return fault(format!("{} is locked", c.name)) }
                if c.keys.iter().any(|k| k.frame + d < 0.0 || k.frame as f64 + d as f64 >= MAX_FRAME) { return fault("shift_keys: a key would leave the timeline") }
                for k in &mut c.keys { k.frame += d }
                c.refresh();
                V::Null
            }
            "looped" => { count(1, 1)?; let c = self.column(layer(0)?, n)?; V::Bool(!self.p.columns[c].loops.is_empty()) }
            "keys" => { count(2, 2)?; let c = words(1)?; let v = self.channel(&a[0], &c, n)?.keys.iter().map(|k| V::Num(k.frame as f64 + 1.0)).collect(); return Ok(V::List(v)) }

            "cell" => { count(2, 2)?; let (c, f) = (self.column(layer(0)?, n)?, frame(1)? as usize); V::Num(self.p.columns[c].cell(f).unwrap_or(0) as f64) }
            // 0 empties the frame, null lets the previous drawing hold.
            "expose" => {
                count(3, 3)?;
                let (c, f) = (self.drawn(layer(0)?, n)?, frame(1)? as usize);
                let v = if matches!(a[2], V::Null) { None } else {
                    let d = num(2)?;
                    if d == 0.0 { Some(STOP) } else {
                        let lv = self.p.columns[c].level;
                        if d != d.trunc() || d < 0.0 || !self.p.levels.get(&lv).is_some_and(|x| x.drawings.contains_key(&(d as u32))) { return fault(format!("expose: this layer has no drawing {d}")) }
                        Some(d as u32)
                    }
                };
                let col = &mut self.p.columns[c];
                let at = col.slot(f).stored();
                col.set(at, v);
                V::Null
            }
            "clear_cells" => {
                count(3, 3)?;
                let (c, x, y) = (self.drawn(layer(0)?, n)?, frame(1)? as usize, frame(2)? as usize);
                let col = &mut self.p.columns[c];
                for f in x..=y { if f >= col.len() { break } let at = col.slot(f).stored(); col.set(at, None) }
                V::Null
            }
            "drawings" => { count(1, 1)?; let c = self.column(layer(0)?, n)?; let v = self.p.levels.get(&self.p.columns[c].level).map(|v| v.drawings.keys().map(|k| V::Num(*k as f64)).collect()).unwrap_or_default(); return Ok(V::List(v)) }
            "copy_drawing" => {
                count(2, 2)?;
                let (c, d) = (self.drawn(layer(0)?, n)?, num(1)?);
                let lv = self.p.columns[c].level;
                let Some(lv) = self.p.levels.get_mut(&lv) else { return fault("copy_drawing: no drawings here") };
                if lv.drawings.len() >= 5000 { return fault("copy_drawing: 5000 drawings at most in a layer") }
                match lv.duplicate(d as u32) { Some(k) => V::Num(k as f64), None => return fault(format!("copy_drawing: this layer has no drawing {d}")) }
            }

            "effects" => { count(1, 1)?; let o = layer(0)?; return Ok(V::List(self.p.graph.chain(o).map(|c| c.fx).unwrap_or_default().into_iter().map(V::Effect).collect())) }
            "add_effect" => {
                count(2, 2)?;
                let (o, t) = (layer(0)?, words(1)?);
                let found = crate::node_fx::all().into_iter().find(|k| { let s = k.spec(); s.inputs.first().is_some_and(|i| i.0 == "Image") && s.outputs.first().is_some_and(|i| i.0 == "Image") && (s.name.eq_ignore_ascii_case(&t) || s.name.split(" / ").any(|n| n.eq_ignore_ascii_case(&t)) || matches!(k, Kind::Addon(i) if i.key() == &*t)) });
                let Some(k) = found else { return fault(format!("add_effect: there is no effect {t}")) };
                if self.p.graph.nodes.len() >= 2000 { return fault("add_effect: too many nodes") }
                match self.p.graph.add_fx(o, k) { Some(e) => V::Effect(e), None => return fault("add_effect: this layer has no node in the compositor") }
            }
            "blend" => { count(1, 1)?; match self.p.graph.blend_of(layer(0)?) { Some(b) => V::Str(crate::node_fx::blend_name(b).into()), None => V::Null } }
            "set_blend" => {
                count(2, 2)?;
                let (o, t) = (layer(0)?, words(1)?);
                let Some(b) = crate::node_fx::BLENDS.iter().position(|b| b.0.eq_ignore_ascii_case(&t)) else { return fault(format!("set_blend: there is no blend mode {t}")) };
                self.p.graph.set_blend(o, b);
                V::Null
            }
            _ => return fault(format!("there is no function {n}")),
        })
    }
    fn column(&self, o: u32, n: &str) -> Res<usize> {
        match self.p.column_of(o) { Some(c) => Ok(c), None => fault(format!("{n}: {} holds no drawings", self.p.name_of(o))) }
    }
    /// A layer whose drawings may be changed.
    fn drawn(&self, o: u32, n: &str) -> Res<usize> {
        let c = self.column(o, n)?;
        if self.p.columns[c].clip.is_some() { return fault(format!("{n}: {} is a video", self.p.name_of(o))) }
        if self.p.columns[c].locked { return fault(format!("{} is locked", self.p.name_of(o))) }
        Ok(c)
    }
    fn all(&mut self, t: &V, n: &str) -> Res<&mut Vec<Channel>> {
        let v = match t {
            V::Layer(o) => self.p.object_mut(*o).filter(|o| o.kind != ObjKind::Camera || !o.channels.is_empty()).map(|o| &mut o.channels),
            V::Effect(e) => self.p.graph.node_mut(*e).map(|e| &mut e.params),
            v => return fault(format!("{n}: a layer or an effect expected, {} found", v.kind())),
        };
        match v { Some(v) => Ok(v), None => fault(format!("{n}: this layer or effect is gone")) }
    }
    fn channel(&mut self, t: &V, c: &str, n: &str) -> Res<&mut Channel> {
        let v = self.all(t, n)?;
        let long = match c.to_lowercase().as_str() { "x" => "position x".to_string(), "y" => "position y".to_string(), c => c.to_string() };
        // An effect may have a parameter called X: the exact name wins.
        let i = v.iter().position(|k| k.name.eq_ignore_ascii_case(c)).or_else(|| v.iter().position(|k| k.name.to_lowercase() == long));
        match i { Some(i) => Ok(&mut v[i]), None => { let have = v.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", "); fault(format!("{n}: no channel {c} here (there are: {have})")) } }
    }
}
pub fn hash(x: u64) -> f64 {
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}
fn interp(s: &str) -> Res<Interp> {
    match Interp::ALL.iter().find(|i| format!("{i:?}").eq_ignore_ascii_case(s)) { Some(i) => Ok(*i), None => fault(format!("{s}: the kinds of key are {}", Interp::ALL.iter().map(|i| format!("{i:?}").to_lowercase()).collect::<Vec<_>>().join(", "))) }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The same work in both languages leaves the same scene.
    #[test]
    fn a_command_animates_layers_and_effects() {
        let mut p = Project::new();
        let o = p.columns[0].obj;
        p.ensure_drawing(0, 0, false);
        let python = crate::python::find(None);
        let g = Given { layers: vec![o], frame: 4, params: vec![("amp".into(), 20.0, false), ("on".into(), 1.0, true)], python: python.clone() };
        let lua = "function go(param)\n for _, l in ipairs(aninim.selected()) do\n  aninim.key(l, 'X', 1, 0)\n  aninim.key(l, 'x', 11, param.amp, 'linear')\n  local d = aninim.copy_drawing(l, 1)\n  aninim.expose(l, 3, d)\n  aninim.expose(l, 5, 0)\n  local e = aninim.add_effect(l, 'Glow')\n  aninim.key(e, 'Radius', 1, 7)\n  aninim.set_blend(l, 'Multiply')\n  aninim.rename(l, aninim.name(l) .. '!')\n  if param.on then print(aninim.frame(), #aninim.keys(l, 'X'), aninim.cell(l, 4), aninim.cell(l, 5), #aninim.effects(l), aninim.blend(l), aninim.effects(l)[1] == e) end\n end\nend";
        let py = "import aninim\ndef go(param):\n for l in aninim.selected():\n  aninim.key(l, 'X', 1, 0)\n  aninim.key(l, 'x', 11, param.amp, 'linear')\n  d = aninim.copy_drawing(l, 1)\n  aninim.expose(l, 3, d)\n  aninim.expose(l, 5, 0)\n  e = aninim.add_effect(l, 'Glow')\n  aninim.key(e, 'Radius', 1, 7)\n  aninim.set_blend(l, 'Multiply')\n  aninim.rename(l, aninim.name(l) + '!')\n  if param.on: print(aninim.frame(), len(aninim.keys(l, 'X')), aninim.cell(l, 4), aninim.cell(l, 5), len(aninim.effects(l)), aninim.blend(l), aninim.effects(l)[0] == e)\n";
        for (lang, text, said) in [(Lang::Lua, lua, "5\t2\t2\t0\t1\tMultiply\ttrue"), (Lang::Python, py, "5 2 2 0 1 Multiply True")] {
            if lang == Lang::Python && python.is_none() { continue }
            let s = |t: &str| Script { lang, path: "addon".into(), text: t.into() };
            let d = run(&s(text), "go", &p, &g).unwrap();
            assert_eq!(d.said, [said]);
            let c = &d.project.object(o).unwrap().channels[crate::model::POS_X];
            assert_eq!((c.keys.len(), c.eval(10.0)), (2, 20.0));
            assert!(d.project.name_of(o).ends_with('!'));
            assert!(p.object(o).unwrap().channels[0].keys.is_empty(), "the scene given is untouched");
            for bad in ["key(L, 'Q', 1, 0)", "expose(L, 1, 99)", "key(L, 'X', 0, 0)", "key(L, 'X', 1, 'a')", "key(L)", "add_effect(L, 'Nope')"] {
                let bad = bad.replace('L', if lang == Lang::Lua { "aninim.selected()[1]" } else { "aninim.selected()[0]" });
                let t = if lang == Lang::Lua { format!("function go()\n aninim.{bad}\nend") } else { format!("import aninim\ndef go(p): aninim.{bad}") };
                let Err(e) = run(&s(&t), "go", &p, &g) else { panic!("{bad}") };
                assert_eq!(e.line, 2, "{bad}: {e}");
            }
        }
    }
    #[test]
    fn every_function_offered_exists() {
        let g = Given::default();
        let mut s = Scene { p: Project::new(), given: &g, said: vec![] };
        for n in BUILT { if !matches!(n, "print" | "stop") { if let Err(e) = s.call(n, vec![]) { assert!(!e.contains("there is no function"), "{n}") } } }
    }
}

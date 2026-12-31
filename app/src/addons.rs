//! Addons: folders anyone can write, holding an `addon.py` or an `addon.lua` that says what is in
//! them: effects for the compositor (a WGSL function run on the graphics card), commands (a
//! function of that file, which changes the scene) and pies. Effects and Lua cannot reach
//! files, the network or other programs; Python can, and the app asks first. The guide is
//! `addons/guide.html`.
use crate::app::Studio;
use crate::widgets::List;
use crate::icon_data as ic;
use crate::node_fx::{Sock, Spec};
use crate::{icons, theme, widgets};
use crate::script::{Fault, Given, Lang, Script};
use eframe::egui::{self, vec2, Color32, Ui};
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

// ---------------------------------------------------------------- what an addon says of itself

/// The file of an addon, one or the other.
const MAIN: [(&str, Lang); 2] = [("addon.py", Lang::Python), ("addon.lua", Lang::Lua)];
fn main_of(dir: &Path) -> Option<(&'static str, Lang)> { MAIN.into_iter().find(|m| dir.join(m.0).is_file()) }
/// Its `addon`, and in Lua the functions it has.
fn manifest(file: &str, lang: Lang, text: &str) -> Result<(Manifest, Vec<String>), String> {
    let (v, fns) = match lang { Lang::Python => crate::python::declared(text).map(|v| (v, vec![])), Lang::Lua => crate::lua::declared(text) }.map_err(|e| format!("{file}, {e}"))?;
    Ok((serde_json::from_value(v).map_err(|e| format!("{file}: {e}"))?, fns))
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
struct Manifest {
    id: String,
    name: String,
    #[serde(default)] version: String,
    #[serde(default)] author: String,
    #[serde(default)] description: String,
    /// Version of this format the addon was written for.
    #[serde(default = "one")] api: u32,
    #[serde(default)] effects: Vec<EffectM>,
    #[serde(default)] commands: Vec<CommandM>,
    #[serde(default)] menus: Vec<MenuM>,
}
/// A pie: up to 8 commands around the pointer.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
struct MenuM {
    id: String, name: String,
    #[serde(default)] key: String,
    #[serde(default)] hint: String,
    items: Vec<String>,
}
fn one() -> u32 { API }
const API: u32 = 1;
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
struct EffectM {
    id: String, name: String, file: String,
    #[serde(default)] hint: String,
    #[serde(default)] params: Vec<Param>,
    #[serde(default = "one")] passes: u32,
    /// How far, in scene pixels, the effect carries the drawing: a factor per parameter. Not
    /// given: the whole picture is worked on.
    #[serde(default)] reach: Option<std::collections::BTreeMap<String, f32>>,
    /// It changes from frame to frame by itself (it reads `scene.frame`).
    #[serde(default)] animated: bool,
    /// It makes a picture rather than changing one.
    #[serde(default)] generator: bool,
}
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
struct CommandM {
    id: String, name: String,
    /// The function of the file; the id when not given.
    #[serde(default)] run: String,
    #[serde(default)] hint: String,
    #[serde(default)] params: Vec<Param>,
}
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Param {
    pub id: String,
    #[serde(default)] pub name: String,
    #[serde(default)] pub default: f32,
    #[serde(default)] pub min: f32,
    #[serde(default = "hundred")] pub max: f32,
    /// Whole numbers only (commands).
    #[serde(default)] pub whole: bool,
    /// A box to tick rather than a number (commands).
    #[serde(default)] pub check: bool,
    #[serde(default)] pub hint: String,
}
fn hundred() -> f32 { 100.0 }

// ---------------------------------------------------------------- effects, as the graph sees them

/// An effect of an addon, ready for the graphics card.
pub struct Effect {
    pub key: String,
    name: &'static str,
    pub hint: String,
    params: &'static [(&'static str, f32, f32, f32)],
    pub code: String,
    /// Changes with anything that changes the picture.
    pub hash: u64,
    pub passes: u32,
    reach: Option<Vec<f32>>,
    pub animated: bool,
    pub generator: bool,
}
impl Effect {
    /// The parameters' values in the order the effect wants them, found by name: a scene keeps
    /// working when an update of the addon adds or moves some.
    pub fn values(&self, names: impl Fn(&str) -> Option<f32>) -> Vec<f32> { self.params.iter().map(|p| names(p.0).unwrap_or(p.1)).collect() }
    /// How far the drawing is carried, in scene pixels; None: anywhere.
    pub fn reach(&self, v: &[f32]) -> Option<f32> {
        self.reach.as_ref().map(|r| r.iter().zip(v).map(|(k, x)| k * x.abs()).sum())
    }
    pub fn params(&self) -> &'static [(&'static str, f32, f32, f32)] { self.params }
}

/// An addon effect in a node: its key, `addon/effect`, kept in a table so that a node kind stays
/// a small number. Scenes hold the key, and open without the addon.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct AddonId(u32);
struct Slot { key: &'static str, missing: &'static str, def: Option<Arc<Effect>>, failed: Option<String> }
static TABLE: RwLock<Vec<Slot>> = RwLock::new(Vec::new());
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// Changes whenever the effects do: pictures made before are out of date.
pub fn generation() -> u64 { GENERATION.load(Ordering::Relaxed) }
fn leak(s: &str) -> &'static str { Box::leak(s.to_string().into_boxed_str()) }
fn table() -> std::sync::RwLockReadGuard<'static, Vec<Slot>> { TABLE.read().unwrap_or_else(|e| e.into_inner()) }
fn table_mut() -> std::sync::RwLockWriteGuard<'static, Vec<Slot>> { TABLE.write().unwrap_or_else(|e| e.into_inner()) }
impl AddonId {
    pub fn of(key: &str) -> AddonId {
        if let Some(i) = table().iter().position(|s| s.key == key) { return AddonId(i as u32) }
        let mut t = table_mut();
        if let Some(i) = t.iter().position(|s| s.key == key) { return AddonId(i as u32) }
        t.push(Slot { key: leak(key), missing: leak(&format!("Missing addon: {key}")), def: None, failed: None });
        AddonId(t.len() as u32 - 1)
    }
    pub fn key(self) -> &'static str { table()[self.0 as usize].key }
    pub fn def(self) -> Option<Arc<Effect>> { table()[self.0 as usize].def.clone() }
    pub fn failed(self) -> Option<String> { table()[self.0 as usize].failed.clone() }
    /// The graphics card refused it: the picture goes through unchanged until the addon changes.
    pub fn fail(self, why: String) { table_mut()[self.0 as usize].failed = Some(why) }
    pub fn spec(self) -> Spec {
        const FILTER: &[(&str, Sock)] = &[("Image", Sock::Image), ("Mask", Sock::Mask)];
        const IMG: &[(&str, Sock)] = &[("Image", Sock::Image)];
        let t = table();
        let s = &t[self.0 as usize];
        match &s.def {
            Some(d) => Spec { name: d.name, cat: "Addons", inputs: if d.generator { &[] } else { FILTER }, outputs: IMG, params: d.params },
            None => Spec { name: s.missing, cat: "Addons", inputs: FILTER, outputs: IMG, params: &[] },
        }
    }
}
impl Serialize for AddonId { fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> { s.serialize_str(self.key()) } }
impl<'de> Deserialize<'de> for AddonId { fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> { Ok(AddonId::of(&String::deserialize(d)?)) } }

/// Every effect that can be used, in the order of their names.
pub fn effects() -> Vec<AddonId> {
    let t = table();
    let mut v: Vec<(&str, u32)> = t.iter().enumerate().filter_map(|(i, s)| s.def.as_ref().map(|d| (d.name, i as u32))).collect();
    v.sort();
    v.into_iter().map(|x| AddonId(x.1)).collect()
}
/// Make these the effects there are.
fn publish(list: Vec<Arc<Effect>>) {
    let ids: Vec<AddonId> = list.iter().map(|e| AddonId::of(&e.key)).collect();
    let mut t = table_mut();
    let mut changed = false;
    for (i, s) in t.iter_mut().enumerate() {
        let new = ids.iter().position(|x| x.0 as usize == i).map(|k| list[k].clone());
        if new.as_ref().map(|d| d.hash) != s.def.as_ref().map(|d| d.hash) { changed = true; s.failed = None; s.def = new }
    }
    if changed { GENERATION.fetch_add(1, Ordering::Relaxed); }
}
#[cfg(test)]
pub fn add_for_tests(e: Arc<Effect>) -> AddonId { let id = AddonId::of(&e.key); table_mut()[id.0 as usize].def = Some(e); id }

// ---------------------------------------------------------------- reading a folder

pub struct Command { pub id: String, pub name: String, pub hint: String, pub params: Vec<Param>, run: String }
pub struct Addon {
    pub id: String, pub name: String, pub version: String, pub author: String, pub description: String,
    pub dir: PathBuf,
    script: Option<Script>,
    pub effects: Vec<Arc<Effect>>,
    pub commands: Vec<Command>,
    pub pies: Vec<crate::pies::Pie>,
    /// What is wrong with it, file by file; the rest works.
    pub errors: Vec<String>,
}
const MAX_FILE: u64 = 1 << 20;
const MAX_PARAMS: usize = 16;

fn good_id(s: &str) -> bool { !s.is_empty() && s.len() <= 40 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') }
/// A file beside the addon's own, never one elsewhere.
fn text(dir: &Path, file: &str) -> Result<String, String> {
    let p = Path::new(file);
    if p.components().count() != 1 || !matches!(p.components().next(), Some(std::path::Component::Normal(_))) || file.contains(':') { return Err(format!("{file}: files sit beside the addon's own, named without a folder")) }
    let p = dir.join(p);
    let m = std::fs::metadata(&p).map_err(|_| format!("{file}: file not found"))?;
    if m.len() > MAX_FILE { return Err(format!("{file}: larger than 1 MB")) }
    std::fs::read_to_string(&p).map(|s| s.trim_start_matches('\u{feff}').to_string()).map_err(|e| format!("{file}: {e}"))
}
fn params(list: &[Param]) -> Result<Vec<Param>, String> {
    if list.len() > MAX_PARAMS { return Err(format!("{MAX_PARAMS} parameters at most")) }
    let mut v: Vec<Param> = vec![];
    for p in list {
        let mut p = p.clone();
        let ok = p.id.chars().next().is_some_and(|c| c.is_ascii_lowercase()) && p.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !ok || p.id.len() > 40 { return Err(format!("parameter {:?}: the id is a small letter, then small letters, digits or _", p.id)) }
        if p.name.trim().is_empty() { p.name = p.id.clone() }
        if v.iter().any(|q| q.id == p.id || q.name == p.name) { return Err(format!("parameter {}: twice the same", p.id)) }
        if p.check { (p.min, p.max) = (0.0, 1.0) }
        if !(p.min.is_finite() && p.max.is_finite() && p.default.is_finite() && p.min < p.max) { return Err(format!("parameter {}: min must be below max", p.id)) }
        p.default = p.default.clamp(p.min, p.max);
        v.push(p);
    }
    Ok(v)
}
fn effect(dir: &Path, addon: &str, m: &EffectM) -> Result<Effect, String> {
    if !good_id(&m.id) { return Err(format!("effect id {:?}: small letters, digits, - and _ only", m.id)) }
    if !(1..=8).contains(&m.passes) { return Err("passes: from 1 to 8".into()) }
    let ps = params(&m.params)?;
    let reach = match &m.reach {
        None => None,
        Some(r) => {
            if let Some(k) = r.keys().find(|k| !ps.iter().any(|p| p.id == **k)) { return Err(format!("reach: there is no parameter {k}")) }
            Some(ps.iter().map(|p| r.get(&p.id).copied().filter(|x| x.is_finite()).unwrap_or(0.0).abs()).collect::<Vec<_>>())
        }
    };
    let src = text(dir, &m.file)?;
    let code = wgsl(&src, &ps).map_err(|e| format!("{}, {e}", m.file))?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&code, m.passes, m.animated, m.generator, &m.name).hash(&mut h);
    for p in &ps { (&p.name, p.default.to_bits(), p.min.to_bits(), p.max.to_bits()).hash(&mut h) }
    for r in reach.iter().flatten() { r.to_bits().hash(&mut h) }
    reach.is_some().hash(&mut h);
    let hash = h.finish();
    // Read again without a change: the names already given out serve again.
    let key = format!("{addon}/{}", m.id);
    if let Some(d) = AddonId::of(&key).def().filter(|d| d.hash == hash) { return Ok(Effect { key, name: d.name, hint: m.hint.clone(), params: d.params, code, hash, passes: m.passes, reach, animated: m.animated, generator: m.generator }) }
    let list: Vec<_> = ps.iter().map(|p| (leak(&p.name), p.default, p.min, p.max)).collect();
    Ok(Effect { key, name: leak(m.name.trim()), hint: m.hint.clone(), params: Box::leak(list.into_boxed_slice()), code, hash, passes: m.passes, reach, animated: m.animated, generator: m.generator })
}
/// The whole shader: the addon's file first, so the lines of its errors are its own, then what
/// the app gives it. Checked here, without the graphics card.
fn wgsl(src: &str, ps: &[Param]) -> Result<String, String> {
    let fields: String = ps.iter().map(|p| format!("{}: f32, ", p.id)).collect();
    let values: Vec<String> = (0..ps.len()).map(|i| format!("aninim_p.v[{}][{}]", i / 4, i % 4)).chain(["0.0".to_string()]).collect();
    let code = format!("{src}\nstruct Param {{ {fields}aninim_unused: f32 }};\nfn aninim_params() -> Param {{ return Param({}); }}\n{}", values.join(", "), include_str!("addon.wgsl"));
    let lines = src.lines().count().max(1);
    let at = |l: Option<naga::SourceLocation>| match l { Some(l) if l.line_number as usize <= lines => format!("line {}: ", l.line_number), _ => String::new() };
    const NEEDS: &str = "the file must hold fn effect(pos: vec2<f32>) -> vec4<f32>";
    let read = std::panic::catch_unwind(|| {
        let m = naga::front::wgsl::parse_str(&code).map_err(|e| {
            let w = at(e.location(&code));
            if w.is_empty() && e.message().contains("effect") { NEEDS.to_string() } else { format!("{w}{}", e.message()) }
        })?;
        if m.entry_points.len() != 1 { return Err("the file holds functions only: no @compute, @vertex or @fragment".to_string()) }
        if m.global_variables.iter().filter(|g| g.1.binding.is_some()).count() != 5 { return Err("the file declares no @group/@binding of its own".into()) }
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&m).map_err(|e| {
            // The smallest part it points at: the expression rather than the whole function.
            let small = e.spans().filter_map(|s| Some((s.0.to_range()?.len(), s.0))).filter(|s| s.0 > 0).min_by_key(|s| s.0).map(|s| s.1.location(&code));
            let w = at(small.or(e.location(&code)));
            let e = e.into_inner();
            let mut t = e.to_string();
            let mut s = std::error::Error::source(&e);
            while let Some(x) = s { t += &format!(": {x}"); s = x.source() }
            if w.is_empty() { format!("{NEEDS} ({t})") } else { format!("{w}{t}") }
        })?;
        Ok(())
    });
    match read { Ok(r) => r?, Err(_) => return Err("this shader cannot be read".into()) }
    Ok(code)
}
fn command(script: &Script, fns: &[String], m: &CommandM) -> Result<Command, String> {
    if !good_id(&m.id) { return Err(format!("command id {:?}: small letters, digits, - and _ only", m.id)) }
    let params = params(&m.params)?;
    let run = if m.run.is_empty() { m.id.replace('-', "_") } else { m.run.clone() };
    // Python is not run to know: some line has to define the name, or import it.
    let there = match script.lang {
        Lang::Lua => fns.contains(&run),
        Lang::Python => script.text.lines().any(|l| l.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|w| w == run) && (l.starts_with(&run) || ["def ", "from ", "import ", "class "].iter().any(|k| l.starts_with(k)))),
    };
    if !there { return Err(format!("there is no function {run} in the file")) }
    Ok(Command { id: m.id.clone(), name: m.name.clone(), hint: m.hint.clone(), params, run })
}
/// The addon in a folder; None when it holds neither `addon.py` nor `addon.lua`.
pub fn read(dir: &Path) -> Option<Addon> {
    let (file, lang) = main_of(dir)?;
    let folder = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut a = Addon { id: folder.clone(), name: folder, version: String::new(), author: String::new(), description: String::new(), dir: dir.to_path_buf(), script: None, effects: vec![], commands: vec![], pies: vec![], errors: vec![] };
    let src = match text(dir, file) { Ok(t) => t, Err(e) => { a.errors.push(e); return Some(a) } };
    let (m, fns) = match manifest(file, lang, &src) { Ok(m) => m, Err(e) => { a.errors.push(e); return Some(a) } };
    let script = Script { lang, path: dir.join(file), text: src };
    if !good_id(&m.id) { a.errors.push(format!("{file}: id {:?}: small letters, digits, - and _ only", m.id)); return Some(a) }
    (a.id, a.name, a.version, a.author, a.description) = (m.id.clone(), m.name.clone(), m.version, m.author, m.description);
    if m.api > API { a.errors.push(format!("written for a newer AniNim (format {}, this one reads {API})", m.api)); return Some(a) }
    if m.effects.len() + m.commands.len() + m.menus.len() > 100 { a.errors.push(format!("{file}: 100 effects, commands and menus at most")); return Some(a) }
    for e in &m.effects {
        match effect(dir, &m.id, e) {
            Ok(e) if a.effects.iter().any(|x| x.key == e.key) => a.errors.push(format!("effect {}: twice the same id", e.key)),
            Ok(e) => a.effects.push(Arc::new(e)),
            Err(x) => a.errors.push(format!("{}: {x}", e.name)),
        }
    }
    for c in &m.commands {
        match command(&script, &fns, c) {
            Ok(c) if a.commands.iter().any(|x| x.id == c.id) => a.errors.push(format!("command {}: twice the same id", c.id)),
            Ok(c) => a.commands.push(c),
            Err(x) => a.errors.push(format!("{}: {x}", c.name)),
        }
    }
    for x in &m.menus {
        let made = if good_id(&x.id) { crate::pies::Pie::new(&m.id, &x.id, &x.name, &x.hint, &x.key, &x.items) } else { Err(format!("pie id {:?}: small letters, digits, - and _ only", x.id)) };
        match made {
            Ok(p) if a.pies.iter().any(|q| q.id == p.id) => a.errors.push(format!("pie {}: twice the same id", p.id)),
            Ok(p) => a.pies.push(p),
            Err(e) => a.errors.push(format!("{}: {e}", x.name)),
        }
    }
    a.script = Some(script);
    Some(a)
}

/// The user's own addons folder.
pub fn own_dir() -> Option<PathBuf> { Some(crate::prefs::data_dir()?.join("addons")) }
/// Where addons are looked for: the user's folder, `addons` beside the app, and `addons` beside
/// the folder the app is in.
fn places() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = own_dir().into_iter().collect();
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        v.push(d.join("addons"));
        if let Some(u) = d.parent() {
            v.push(u.join("addons"));
            // Inside AniNim.app, the program is in Contents/MacOS and its files in Contents/Resources.
            if cfg!(target_os = "macos") { v.push(u.join("Resources/addons")) }
        }
    }
    v
}
fn folders(places: &[PathBuf]) -> Vec<PathBuf> {
    let mut v = vec![];
    for p in places {
        let mut l: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| main_of(p).is_some()).collect();
        l.sort();
        v.extend(l);
    }
    v.truncate(200);
    v
}
type Stamp = Vec<(PathBuf, u64, Option<std::time::SystemTime>)>;
fn stamp(folders: &[PathBuf]) -> Stamp {
    folders.iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .filter_map(|e| { let m = e.metadata().ok()?; m.is_file().then(|| (e.path(), m.len(), m.modified().ok())) }).collect()
}

// ---------------------------------------------------------------- in the app

/// A command waiting for its parameters, or showing what it said.
pub struct Ask { addon: String, command: String, values: Vec<f32>, out: Result<Vec<String>, String>, ran: bool,
    /// Written in Python, by someone the user has not said yes to.
    unknown: bool,
}
#[derive(Default)]
pub struct Set {
    pub list: Vec<Addon>,
    stamp: Stamp,
    looked: f64,
    focused: bool,
    pub ask: Option<Ask>,
    /// Values last given to each command.
    kept: std::collections::HashMap<String, Vec<f32>>,
    /// Name typed for a new addon.
    new: Option<String>,
    note: Option<Result<String, String>>,
    /// The Python found, looked for again with the addons.
    python: Option<PathBuf>,
    /// Open the preferences on the addons.
    pub manage: bool,
}
impl Set {
    fn load(&mut self, places: &[PathBuf], off: &[String]) {
        let f = folders(places);
        self.stamp = stamp(&f);
        self.list.clear();
        for d in f {
            let Some(a) = read(&d) else { continue };
            // The user's own copy goes before one that came with the app.
            if self.list.iter().any(|b| b.id == a.id) { continue }
            self.list.push(a);
        }
        self.list.sort_by_key(|a| a.name.to_lowercase());
        self.publish(off);
    }
    fn publish(&self, off: &[String]) { publish(self.list.iter().filter(|a| !off.contains(&a.id)).flat_map(|a| a.effects.iter().cloned()).collect()) }
}
/// Look at the addon folders again, and use what changed.
pub fn reload(st: &mut Studio) {
    let off = st.prefs.addons_off.clone();
    st.addons.load(&places(), &off);
    st.addons.python = crate::python::find(st.prefs.python.as_deref());
    st.project.graph.sync_addons();
}
/// Files changed by an editor are taken in when the app comes back to the front, and every
/// second while the addons are on screen.
pub fn follow(ctx: &egui::Context, st: &mut Studio, shown: bool) {
    let (now, focused) = ctx.input(|i| (i.time, i.focused));
    let back = focused && !st.addons.focused;
    st.addons.focused = focused;
    if shown { ctx.request_repaint_after(std::time::Duration::from_secs(1)) }
    if !(back || shown && now - st.addons.looked > 1.0) { return }
    st.addons.looked = now;
    if stamp(&folders(&places())) != st.addons.stamp { reload(st) }
}

/// The commands of the addons in use, in the Addons menu.
pub fn menu(ui: &mut Ui, st: &mut Studio) {
    ui.set_min_width(220.0);
    let mut pick = None;
    let mut any = false;
    for a in st.addons.list.iter().filter(|a| !a.commands.is_empty() && !st.prefs.addons_off.contains(&a.id)) {
        any = true;
        ui.label(egui::RichText::new(&a.name).size(11.0).color(theme::dim()));
        for c in &a.commands {
            let text = if c.params.is_empty() { c.name.clone() } else { format!("{}…", c.name) };
            let r = icons::entry(ui, &ic::PLAY, &text);
            let r = if c.hint.is_empty() { r } else { r.on_hover_text(&c.hint) };
            if r.clicked() { pick = Some((a.id.clone(), c.id.clone())); ui.close_menu() }
        }
    }
    if !any { ui.weak("No addon command"); }
    ui.separator();
    if icons::entry(ui, &ic::MESH_CIRCLE, "Customize pies…").clicked() { crate::pies::edit(st, None); ui.close_menu() }
    if icons::entry(ui, &ic::PREFERENCES, "Manage addons…").clicked() { (st.show_prefs, st.addons.manage) = (true, true); ui.close_menu() }
    if let Some((a, c)) = pick { start(st, &a, &c) }
}
fn find<'a>(l: &'a [Addon], a: &str, c: &str) -> Option<&'a Command> { l.iter().find(|x| x.id == a)?.commands.iter().find(|x| x.id == c) }
/// How a folder is remembered once its Python may run.
fn mark(dir: &Path) -> String { dir.to_string_lossy().to_string() }
/// Windows does not tell capitals apart in paths: an addon allowed under `%APPDATA%/Aninim`, the
/// folder's earlier spelling, stays allowed.
fn trusted(list: &[String], dir: &Path) -> bool {
    if !cfg!(windows) { return list.contains(&mark(dir)) }
    let m = mark(dir).to_lowercase(); list.iter().any(|x| x.to_lowercase() == m)
}
/// Ask for the command's parameters, or run it at once when it has none.
pub fn start(st: &mut Studio, a: &str, c: &str) {
    let Some(cmd) = find(&st.addons.list, a, c) else { return };
    let key = format!("{a}/{c}");
    let values = st.addons.kept.get(&key).filter(|v| v.len() == cmd.params.len()).cloned().unwrap_or_else(|| cmd.params.iter().map(|p| p.default).collect());
    let unknown = st.addons.list.iter().any(|x| x.id == a && x.script.as_ref().is_some_and(|s| s.lang == Lang::Python) && !trusted(&st.prefs.addons_trusted, &x.dir));
    let none = cmd.params.is_empty() && !unknown;
    st.addons.ask = Some(Ask { addon: a.into(), command: c.into(), values, out: Ok(vec![]), ran: false, unknown });
    if none {
        go(st);
        // Nothing to read: the status bar says enough.
        if st.addons.ask.as_ref().is_some_and(|k| matches!(&k.out, Ok(v) if v.is_empty())) { st.addons.ask = None }
    }
}
/// Run the command being asked about, as one undo step. Again: with the same settings, without
/// asking.
fn go(st: &mut Studio) {
    let Some((a, c, values)) = st.addons.ask.as_ref().filter(|k| !k.unknown).map(|k| (k.addon.clone(), k.command.clone(), k.values.clone())) else { return };
    let name = find(&st.addons.list, &a, &c).map_or(String::new(), |c| c.name.clone());
    crate::repeat::first(st, &name, go_now, move |st| {
        let open = st.addons.ask.take();
        st.addons.ask = Some(Ask { addon: a.clone(), command: c.clone(), values: values.clone(), out: Ok(vec![]), ran: false, unknown: false });
        go_now(st);
        st.addons.ask = open;
    })
}
fn go_now(st: &mut Studio) {
    let Some(mut ask) = st.addons.ask.take() else { return };
    if let Some(cmd) = find(&st.addons.list, &ask.addon, &ask.command) {
        let params = cmd.params.iter().zip(&ask.values).map(|(p, v)| (p.id.clone(), *v as f64, p.check)).collect();
        let name = cmd.name.clone();
        let given = Given { layers: targets(st), frame: st.frame, params, python: st.addons.python.clone() };
        // The script is out of the list while it runs: the scene is borrowed whole.
        let list = std::mem::take(&mut st.addons.list);
        let script = list.iter().find(|x| x.id == ask.addon).and_then(|x| x.script.as_ref());
        let r = script.zip(find(&list, &ask.addon, &ask.command)).map(|(s, cmd)| st.run_script(s, &cmd.run, &given));
        st.addons.list = list;
        ask.out = match r { Some(Ok(v)) => Ok(v), Some(Err(Fault { line: 0, text })) => Err(text), Some(Err(e)) => Err(e.to_string()), None => Err("this command is gone".into()) };
        st.status = match &ask.out { Ok(v) => format!("{name}: {}", v.last().map_or("done", |s| s)), Err(e) => format!("{name}: {e}") };
        st.addons.kept.insert(format!("{}/{}", ask.addon, ask.command), ask.values.clone());
        ask.ran = true;
    }
    st.addons.ask = Some(ask);
}
/// What `selected()` gives: the layers selected in the timeline, bottom first, or the active
/// one (the camera too, when it is what is being animated).
fn targets(st: &Studio) -> Vec<u32> {
    let mut v: Vec<u32> = st.sheet.layers.iter().copied().filter(|o| st.project.object(*o).is_some()).collect();
    if v.is_empty() { v.push(st.obj) }
    v.sort_by_key(|o| (st.project.column_of(*o).unwrap_or(usize::MAX), *o));
    v
}
/// The window of a command.
pub fn window(ctx: &egui::Context, st: &mut Studio) {
    let Some(mut ask) = st.addons.ask.take() else { return };
    let Some(cmd) = find(&st.addons.list, &ask.addon, &ask.command) else { return };
    if ask.values.len() != cmd.params.len() { ask.values = cmd.params.iter().map(|p| p.default).collect() }
    let (mut open, mut run, mut undo, mut trust) = (true, false, false, false);
    let by = st.addons.list.iter().find(|x| x.id == ask.addon).map(|x| (x.name.clone(), mark(&x.dir))).unwrap_or_default();
    crate::widgets::by_top(ctx, egui::Id::new("addon command"), None);
    egui::Window::new(&cmd.name).id(egui::Id::new("addon command")).order(egui::Order::Foreground).open(&mut open).collapsible(false).resizable(false)
        .default_pos(ctx.screen_rect().center() - vec2(160.0, 160.0)).show(ctx, |ui| {
        ui.set_width(320.0);
        if !cmd.hint.is_empty() { ui.add(egui::Label::new(egui::RichText::new(&cmd.hint).color(theme::soft())).wrap()); ui.add_space(4.0); }
        for (p, v) in cmd.params.iter().zip(&mut ask.values) {
            let r = ui.scope(|ui| {
                if p.check { let mut on = *v != 0.0; if crate::widgets::check(ui, &mut on, &p.name).changed() { *v = on as u8 as f32 } }
                else if p.whole && p.min >= 0.0 { let mut n = v.round() as usize; if widgets::slider_int(ui, &p.name, &mut n, p.min.ceil() as usize..=p.max as usize) { *v = n as f32 } }
                else if widgets::slider(ui, &p.name, v, p.min..=p.max) && p.whole { *v = v.round() }
            }).response;
            if !p.hint.is_empty() { r.on_hover_text(&p.hint); }
        }
        ui.add_space(6.0);
        if ask.unknown {
            ui.add(egui::Label::new(egui::RichText::new(format!("{} is written in Python. Like any program, it can read and change your files and use the network. Allow it only if you trust who made it.", by.0)).color(theme::soft())).wrap());
            ui.add_space(4.0);
            trust = icons::labeled(ui, &ic::CHECKMARK, "Allow and run").clicked();
            return;
        }
        ui.horizontal(|ui| {
            run = icons::labeled(ui, &ic::PLAY, if ask.ran { "Run again" } else { "Run" }).clicked();
            undo = ask.ran && icons::labeled(ui, &ic::LOOP_BACK, "Undo").clicked();
        });
        match &ask.out {
            Err(e) => { ui.add(egui::Label::new(egui::RichText::new(e).color(bad())).wrap()); }
            Ok(v) if !v.is_empty() => { egui::ScrollArea::vertical().id_salt("said").max_height(160.0).show_list(ui, |ui| for l in v { ui.add(egui::Label::new(egui::RichText::new(l).size(11.5).color(theme::soft())).wrap()); }); }
            _ => {}
        }
    });
    if trust { st.prefs.addons_trusted.push(by.1); ask.unknown = false; run = true }
    if open { st.addons.ask = Some(ask) }
    if run { go(st) }
    if undo { st.undo() }
}
fn bad() -> Color32 { theme::tone(Color32::from_rgb(0xf0, 0x80, 0x70)) }

/// The Addons page of the preferences.
pub fn page(ui: &mut Ui, st: &mut Studio) {
    ui.add(egui::Label::new(egui::RichText::new("Addons add effects to the compositor, commands to the Addons menu, and pies. Effects and commands in Lua cannot reach your files or the network. Commands in Python can: you are asked before the first one runs.").color(theme::soft())).wrap());
    let mut again = false;
    ui.horizontal_wrapped(|ui| {
        if icons::labeled(ui, &ic::IMPORT, "Install…").on_hover_text("An addon in a .zip. It can also be dropped on the window.").clicked() {
            if let Some(p) = crate::web::FileDialog::new().add_filter("Addon", &["zip"]).pick_file() { install(st, &p) }
        }
        if icons::labeled(ui, &ic::ADD, "New addon…").on_hover_text("A folder with an effect and a command that work, to start from").clicked() { st.addons.new = Some("My addon".into()) }
        if icons::labeled(ui, &ic::FILE_FOLDER, "Open folder").clicked() { if let Some(d) = own_dir() { let _ = std::fs::create_dir_all(&d); show_folder(&d) } }
        again = icons::labeled(ui, &ic::FILE_REFRESH, "Reload").clicked();
    });
    if let Some(mut n) = st.addons.new.take() {
        let mut keep = true;
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut n).margin(vec2(8.0, 4.0)).desired_width(200.0));
            let py = icons::labeled(ui, &ic::CHECKMARK, "In Python").on_hover_text("Everything Python can do. Needs Python on the computer.").clicked();
            let lua = icons::labeled(ui, &ic::CHECKMARK, "In Lua").on_hover_text("Works on any computer, and cannot reach files or the network").clicked();
            if py || lua {
                keep = false;
                let lang = if py { Lang::Python } else { Lang::Lua };
                st.addons.note = Some(own_dir().ok_or("no settings folder".to_string()).and_then(|d| create(&d, &n, lang)).map(|d| { if py { st.prefs.addons_trusted.push(mark(&d)) } show_folder(&d); format!("Created in {}. Changes to its files show here at once.", d.display()) }));
                again = true;
            }
            if icons::btn(ui, &ic::X, "Cancel").clicked() { keep = false }
        });
        if keep { st.addons.new = Some(n) }
    }
    if let Some(n) = &st.addons.note { let (t, c) = match n { Ok(t) => (t, theme::soft()), Err(t) => (t, bad()) }; ui.add(egui::Label::new(egui::RichText::new(t).size(11.5).color(c)).wrap()); }
    ui.horizontal(|ui| {
        let t = st.addons.python.as_ref().map_or("Python: not found".to_string(), |p| format!("Python: {}", p.display()));
        if icons::btn(ui, &ic::FILE_FOLDER, "Choose the Python that runs the commands").clicked() { if let Some(p) = crate::web::FileDialog::new().add_filter("Python", &["exe"]).pick_file() { st.prefs.python = Some(p); again = true } }
        if st.prefs.python.is_some() && icons::btn(ui, &ic::X, "Back to the Python found by itself").clicked() { st.prefs.python = None; again = true }
        ui.add(egui::Label::new(egui::RichText::new(t).size(11.0).color(theme::dim())).truncate());
    });
    ui.add_space(4.0);
    if st.addons.list.is_empty() { ui.weak("No addon yet."); }
    let (mut flip, mut pie) = (None, None);
    for a in &st.addons.list {
        let on = !st.prefs.addons_off.contains(&a.id);
        egui::Frame::none().fill(theme::card()).rounding(12.0).inner_margin(10.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let mut v = on;
                if crate::widgets::check(ui, &mut v, egui::RichText::new(&a.name).strong().color(theme::strong())).changed() { flip = Some(a.id.clone()) }
                ui.weak(&a.version);
                if let Some(s) = a.script.as_ref().filter(|_| !a.commands.is_empty()) { ui.weak(format!("{:?}", s.lang)); }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icons::btn(ui, &ic::FILE_FOLDER, &a.dir.display().to_string()).clicked() { show_folder(&a.dir) }
                    if !a.author.is_empty() { ui.weak(&a.author); }
                });
            });
            if !a.description.is_empty() { ui.add(egui::Label::new(egui::RichText::new(&a.description).size(11.5).color(theme::soft())).wrap()); }
            let names = |v: Vec<&str>| v.join(", ");
            if !a.effects.is_empty() { ui.add(egui::Label::new(egui::RichText::new(format!("Effects: {}", names(a.effects.iter().map(|e| e.name).collect()))).size(11.0).color(theme::dim())).wrap()); }
            if !a.commands.is_empty() { ui.add(egui::Label::new(egui::RichText::new(format!("Commands: {}", names(a.commands.iter().map(|c| c.name.as_str()).collect()))).size(11.0).color(theme::dim())).wrap()); }
            if !a.pies.is_empty() { ui.horizontal(|ui| {
                ui.add(egui::Label::new(egui::RichText::new(format!("Pies: {}", names(a.pies.iter().map(|p| p.name.as_str()).collect()))).size(11.0).color(theme::dim())));
                if on && icons::labeled(ui, &ic::OPTIONS, "Customize…").clicked() { pie = Some(a.pies[0].id.clone()) }
            }); }
            let failed = a.effects.iter().filter_map(|e| AddonId::of(&e.key).failed().map(|f| format!("{}: {f}", e.name)));
            for e in a.errors.iter().cloned().chain(failed) { ui.add(egui::Label::new(egui::RichText::new(e).size(11.5).color(bad())).wrap()); }
        });
    }
    if !crate::gpu_fx::card() { ui.colored_label(bad(), "No graphics card the effects can use here: addon effects leave the picture as it is."); }
    if let Some(id) = pie { crate::pies::edit(st, Some(&id)) }
    if let Some(id) = flip {
        let off = &mut st.prefs.addons_off;
        if off.contains(&id) { off.retain(|x| *x != id) } else { off.push(id) }
        again = true;
    }
    if again { reload(st) }
}
pub fn show_folder(d: &Path) { let _ = std::process::Command::new(if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(d).spawn(); }

/// Install an addon from a `.zip`, and say how it went.
pub fn install(st: &mut Studio, file: &Path) {
    let r = own_dir().ok_or("no settings folder".to_string()).and_then(|d| unpack(file, &d).map(|id| (mark(&d.join(&id)), id)));
    // Another version is another author's word: it is asked about again.
    let r = r.map(|(m, id)| { st.prefs.addons_trusted.retain(|x| *x != m); id });
    reload(st);
    st.status = match &r { Ok(id) => format!("Addon {id} installed"), Err(e) => format!("Addon not installed: {e}") };
    st.addons.note = Some(r.map(|id| format!("{id} installed")));
    (st.show_prefs, st.addons.manage) = (true, true);
}
/// True for a `.zip` that holds an addon.
pub fn is_addon(file: &Path) -> bool {
    file.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        && std::fs::File::open(file).ok().and_then(|f| zip::ZipArchive::new(f).ok()).is_some_and(|z| root_of(&z).is_some())
}
/// Folder of the addon's file inside the archive: its root, or the one folder it holds.
fn root_of<R: std::io::Read + std::io::Seek>(z: &zip::ZipArchive<R>) -> Option<String> {
    z.file_names().filter(|n| n.matches('/').count() <= 1).find_map(|n| MAIN.iter().find_map(|m| n.strip_suffix(m.0)).filter(|r| r.is_empty() || r.ends_with('/')).map(String::from))
}
fn unpack(file: &Path, into: &Path) -> Result<String, String> {
    use std::io::Read;
    let err = |e: &dyn std::fmt::Display| e.to_string();
    let mut z = zip::ZipArchive::new(std::fs::File::open(file).map_err(|e| err(&e))?).map_err(|e| err(&e))?;
    let root = root_of(&z).ok_or("there is no addon.py or addon.lua in this file")?;
    // Only the files beside it, by their bare names: nothing lands elsewhere.
    let mut files: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..z.len() {
        let f = z.by_index(i).map_err(|e| err(&e))?;
        let Some(n) = f.name().strip_prefix(&root).map(String::from) else { continue };
        let plain = !n.is_empty() && n.len() < 100 && !n.starts_with('.') && !n.ends_with(['.', ' ']) && n.chars().all(|c| c.is_alphanumeric() || " ._-()".contains(c));
        if f.is_dir() || !plain { continue }
        if files.len() >= 200 { return Err("more than 200 files".into()) }
        let mut b = vec![];
        f.take(MAX_FILE * 8 + 1).read_to_end(&mut b).map_err(|e| err(&e))?;
        if b.len() as u64 > MAX_FILE * 8 { return Err(format!("{n} is larger than 8 MB")) }
        files.push((n, b));
    }
    let (name, lang, f) = MAIN.iter().find_map(|m| Some((m.0, m.1, files.iter().find(|f| f.0 == m.0)?))).ok_or("there is no addon.py or addon.lua in this file")?;
    let (m, _) = manifest(name, lang, String::from_utf8_lossy(&f.1).trim_start_matches('\u{feff}'))?;
    if !good_id(&m.id) { return Err(format!("{name}: id {:?}", m.id)) }
    let dir = into.join(&m.id);
    if dir.exists() {
        // The version there is kept aside, not lost.
        let old = into.parent().unwrap_or(into).join("addons-old");
        std::fs::create_dir_all(&old).map_err(|e| err(&e))?;
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        std::fs::rename(&dir, old.join(format!("{}-{t}", m.id))).map_err(|e| format!("the version already there cannot be moved aside: {e}"))?;
    }
    std::fs::create_dir_all(&dir).map_err(|e| err(&e))?;
    for (n, b) in files { std::fs::write(dir.join(&n), b).map_err(|e| format!("{n}: {e}"))? }
    Ok(m.id)
}
/// A new addon with one effect and one command that work.
fn create(into: &Path, name: &str, lang: Lang) -> Result<PathBuf, String> {
    let name: String = name.trim().chars().filter(|c| !c.is_control()).take(60).collect();
    let mut id = String::new();
    for c in name.to_lowercase().chars() { if c.is_ascii_alphanumeric() { id.push(c) } else if !id.is_empty() && !id.ends_with('-') { id.push('-') } }
    let id: String = id.trim_end_matches('-').chars().take(40).collect();
    if id.is_empty() { return Err("give it a name with letters or digits".into()) }
    let dir = into.join(&id);
    if dir.exists() { return Err(format!("{} exists already", dir.display())) }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let (file, main) = match lang { Lang::Python => ("addon.py", include_str!("../assets/addon/addon.py")), Lang::Lua => ("addon.lua", include_str!("../assets/addon/addon.lua")) };
    // A text of JSON reads the same in both languages.
    let main = main.replace("\"ADDON_ID\"", &serde_json::json!(id).to_string()).replace("\"ADDON_NAME\"", &serde_json::json!(name).to_string());
    for (f, t) in [(file, main.as_str()), ("effect.wgsl", include_str!("../assets/addon/effect.wgsl"))] {
        std::fs::write(dir.join(f), t).map_err(|e| format!("{f}: {e}"))?;
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Drawing, Project};
    use crate::node_fx::Kind;
    fn dir(name: &str) -> PathBuf {
        let d = crate::prefs::data_dir().unwrap().join("addon-tests").join(name);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    /// Written as JSON, which a Python dictionary without true, false or null is.
    fn write(d: &Path, json: &str, files: &[(&str, &str)]) { std::fs::write(d.join("addon.py"), format!("addon = {json}\ndef e(param): pass\n")).unwrap(); for (n, t) in files { std::fs::write(d.join(n), t).unwrap() } }
    fn one(d: &Path, wgsl: &str) -> Addon { write(d, r#"{"id":"t","name":"T","effects":[{"id":"e","name":"E","file":"e.wgsl","params":[{"id":"size","name":"Size","default":5}]}]}"#, &[("e.wgsl", wgsl)]); read(d).unwrap() }
    /// A scene with a disc drawn on its first layer.
    fn scene() -> (Project, u32) {
        let mut p = Project::new();
        (p.width, p.height) = (200, 120);
        p.ensure_drawing(0, 0, false);
        let Some(Drawing::Raster(r)) = p.drawing_mut(0, 0) else { panic!() };
        let r = Arc::make_mut(r);
        let w = r.w;
        for (i, c) in r.px.edit().chunks_exact_mut(4).enumerate() { let (x, y) = ((i as u32 % w) as f32 - 100.0, (i as u32 / w) as f32 - 60.0); if x * x + y * y < 1600.0 { c.copy_from_slice(&[200, 120, 60, 255]) } }
        let o = p.columns[0].obj;
        (p, o)
    }
    #[test]
    fn mistakes_in_an_addon_are_told_with_their_line() {
        let d = dir("mistakes");
        let ok = "fn effect(pos: vec2<f32>) -> vec4<f32> { return image(pos) * param.size; }";
        assert!(one(&d, ok).errors.is_empty(), "{:?}", one(&d, ok).errors);
        for (src, want) in [
            ("\nfn effect(pos: vec2<f32>) -> vec4<f32> {\n return imagee(pos);\n}", "line 3"),
            ("fn effect(pos: vec2<f32>) -> vec4<f32> {\n return 1.0;\n}", "line 2"),
            ("fn other() {}", "must hold fn effect"), ("", "must hold fn effect"),
            ("@group(0) @binding(9) var<storage, read_write> z: array<u32>;\nfn effect(pos: vec2<f32>) -> vec4<f32> { return image(pos); }", "@binding"),
            ("@compute @workgroup_size(1) fn m() {}\nfn effect(pos: vec2<f32>) -> vec4<f32> { return image(pos); }", "functions only"),
            ("fn effect(pos: vec2<f32>) -> vec4<f32> { return image(pos) * param.sise; }", "line 1"),
        ] { let e = one(&d, src).errors; assert!(e.len() == 1 && e[0].contains(want), "{src:?}: {e:?}") }
        for (json, want) in [
            ("{", "addon.py, line"), (r#"{"id":"A b","name":"x"}"#, "id"), (r#"{"id":"a","name":"x","api":9}"#, "newer"), (r#"{"id":"a","name":"x","colour":1}"#, "colour"),
            (r#"{"id":"a","name":"x","effects":[{"id":"e","name":"E","file":"../e.wgsl"}]}"#, "without a folder"), (r#"{"id":"a","name":"x","effects":[{"id":"e","name":"E","file":"C:e.wgsl"}]}"#, "without a folder"),
            (r#"{"id":"a","name":"x","effects":[{"id":"e","name":"E","file":"no.wgsl"}]}"#, "not found"),
            (r#"{"id":"a","name":"x","commands":[{"id":"e","name":"E","params":[{"id":"Size"}]}]}"#, "Size"),
            (r#"{"id":"a","name":"x","commands":[{"id":"no-one","name":"E"}]}"#, "no function no_one"),
        ] { write(&d, json, &[]); let e = read(&d).unwrap().errors; assert!(e.len() == 1 && e[0].contains(want), "{json}: {e:?}") }
    }
    #[test]
    fn the_addons_that_come_with_the_app_are_read() {
        let found = folders(&[Path::new(env!("CARGO_MANIFEST_DIR")).join("../addons")]);
        let l: Vec<Addon> = found.iter().map(|d| read(d).unwrap()).collect();
        assert_eq!(l.iter().map(|a| (a.id.as_str(), a.pies.len(), a.errors.len())).collect::<Vec<_>>(), [("pie-menu", 3, 0)]);
    }
    #[test]
    fn a_new_addon_works_and_travels_in_a_zip() {
        let d = dir("new");
        let made = create(&d, "  Mon \"Addon\" 2 ", Lang::Python).unwrap();
        assert!(made.ends_with("mon-addon-2"));
        let a = read(&made).unwrap();
        assert_eq!((a.errors.len(), a.effects.len(), a.commands.len(), a.name.as_str()), (0, 1, 1, "Mon \"Addon\" 2"), "{:?}", a.errors);
        assert!(create(&d, "Mon addon 2", Lang::Lua).is_err() && create(&d, " !? ", Lang::Lua).is_err());
        // The same addon in the two languages, and its command does the same.
        let b = read(&create(&d, "é \"Lua\" \\", Lang::Lua).unwrap()).unwrap();
        assert_eq!((b.errors.len(), b.name.as_str(), b.effects[0].reach(&[1.0; 3])), (0, "é \"Lua\" \\", Some(0.0)), "{:?}", b.errors);
        let (p, o) = scene();
        let python = crate::python::find(None);
        for x in [&a, &b] {
            let s = x.script.as_ref().unwrap();
            if s.lang == Lang::Python && python.is_none() { continue }
            let g = Given { layers: vec![o], frame: 2, params: x.commands[0].params.iter().map(|p| (p.id.clone(), p.default as f64, p.check)).collect(), python: python.clone() };
            let r = crate::script::run(s, &x.commands[0].run, &p, &g).unwrap();
            let c = &r.project.object(o).unwrap().channels[0];
            assert_eq!((r.said, c.keys.len(), c.eval(2.0), c.eval(14.0)), (vec!["1 layer(s) slide in".to_string()], 2, c.default - 600.0, c.default));
        }
        let z = d.join("a.zip");
        let mut w = zip::ZipWriter::new(std::fs::File::create(&z).unwrap());
        use std::io::Write;
        for (n, t) in [("mine/addon.py", r#"addon = {"id":"mine","name":"Mine"}"#), ("mine/a.txt", "x"), ("mine/../../out.txt", "x"), ("mine/sub/b.txt", "x"), ("evil.txt", "x")] { w.start_file(n, zip::write::SimpleFileOptions::default()).unwrap(); w.write_all(t.as_bytes()).unwrap(); }
        w.finish().unwrap();
        assert!(is_addon(&z) && !is_addon(&made.join("addon.py")));
        let into = d.join("installed/addons");
        for _ in 0..2 { assert_eq!(unpack(&z, &into).unwrap(), "mine") }
        let mut v: Vec<_> = std::fs::read_dir(into.join("mine")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        v.sort();
        assert_eq!(v, ["a.txt", "addon.py"], "only the files beside the addon's own");
        assert!(!d.join("out.txt").exists() && !d.join("installed/out.txt").exists());
        assert_eq!(std::fs::read_dir(d.join("installed/addons-old")).unwrap().count(), 1, "the version replaced is kept");
    }
    #[test]
    fn scenes_open_without_their_addon_and_follow_its_updates() {
        let d = dir("life");
        let src = "fn effect(pos: vec2<f32>) -> vec4<f32> { return image(pos) * vec4<f32>(0.5, 0.5, 0.5, 1.0); }";
        let json = |ps: &str| format!(r#"{{"id":"life","name":"L","effects":[{{"id":"e","name":"E","file":"e.wgsl","reach":{{}},"params":[{ps}]}}]}}"#);
        write(&d, &json(r#"{"id":"a","name":"A","default":3},{"id":"b","name":"B","default":4}"#), &[("e.wgsl", src)]);
        let (mut p, o) = scene();
        let id = AddonId::of("life/e");
        assert!(id.def().is_none());
        let k = Kind::Addon(id);
        assert_eq!(serde_json::to_string(&k).unwrap(), r#"{"Addon":"life/e"}"#);
        assert_eq!(serde_json::from_str::<Kind>(r#"{"Addon":"life/e"}"#).unwrap(), k);
        // Not installed: the picture goes through.
        let plain = crate::render::render_frame(&p, 0, 1.0, false);
        let n = p.graph.add_fx(o, k).unwrap();
        assert!(k.spec().name.contains("life/e") && k.note().unwrap().0);
        assert_eq!(crate::render::render_frame(&p, 0, 1.0, false).data(), plain.data());
        // Installed: the node gets its parameters.
        add_for_tests(read(&d).unwrap().effects[0].clone());
        p.graph.sync_addons();
        assert_eq!(p.graph.node(n).unwrap().params.len(), 2);
        if crate::gpu_fx::for_addons().is_some() { assert_ne!(crate::render::render_frame(&p, 0, 1.0, false).data(), plain.data()) }
        p.graph.node_mut(n).unwrap().params[1].default = 9.0;
        let v = p.graph.add(Kind::Value, [0.0; 2]);
        assert!(p.graph.connect(v, 0, n, 3), "a value into B");
        // Updated: A is gone, C is new, B keeps its value and its link.
        write(&d, &json(r#"{"id":"c","name":"C","default":7},{"id":"b","name":"B","default":4}"#), &[]);
        add_for_tests(read(&d).unwrap().effects[0].clone());
        p.graph.sync_addons();
        let m = p.graph.node(n).unwrap();
        assert_eq!(m.params.iter().map(|c| (c.name.as_str(), c.default)).collect::<Vec<_>>(), [("C", 7.0), ("B", 9.0)]);
        assert_eq!(p.graph.source(n, 3).map(|l| l.from), Some(v));
    }
    #[test]
    fn effects_place_themselves_in_the_scene_whatever_the_picture() {
        let Some(g) = crate::gpu_fx::for_addons() else { return };
        let d = dir("place");
        let a = one(&d, "fn effect(pos: vec2<f32>) -> vec4<f32> { if scene.pass_index == 0 { return image(pos); } return vec4<f32>(pos.x / 100.0, pos.y / 100.0, f32(scene.frame == 3.0), 1.0); }");
        assert!(a.errors.is_empty(), "{:?}", a.errors);
        let e = &a.effects[0];
        // The same point of the scene, at two resolutions and margins.
        let p = |w, h, s, o: [f32; 2]| g.addon(e, &crate::node_fx::blank(w, h), &[5.0], s, o, [100.0, 100.0], 3.0).unwrap().unwrap();
        assert!(a.effects[0].passes == 1 && p(8, 8, 1.0, [0.0; 2]).data().iter().all(|x| *x == 0), "the first pass is a copy");
        let a = one(&d, "fn effect(pos: vec2<f32>) -> vec4<f32> { return vec4<f32>(pos.x / 100.0, pos.y / 100.0, f32(scene.frame == 3.0), 1.0); }");
        let e = &a.effects[0];
        let p = |w, h, s, o: [f32; 2]| g.addon(e, &crate::node_fx::blank(w, h), &[5.0], s, o, [100.0, 100.0], 3.0).unwrap().unwrap();
        let (x, y) = (p(100, 100, 1.0, [0.0; 2]).pixel(50, 20).unwrap(), p(220, 220, 2.0, [10.0; 2]).pixel(111, 51).unwrap());
        assert!((x.red() as i32 - y.red() as i32).abs() <= 1 && (x.green() as i32 - y.green() as i32).abs() <= 1 && x.blue() == 255, "{x:?} {y:?}");
        assert!((x.red() as f32 / 255.0 - 0.505).abs() < 0.003, "the middle of the pixel");
        // The input comes back exactly, wherever the picture starts.
        let a = one(&d, "fn effect(pos: vec2<f32>) -> vec4<f32> { return image(pos); }");
        let mut src = crate::node_fx::blank(37, 23);
        for (i, c) in src.data_mut().chunks_exact_mut(4).enumerate() { c.copy_from_slice(&[(i * 7 % 200) as u8, (i % 200) as u8, 3, 200]) }
        for s in [0.37, 1.0, 2.5] { assert_eq!(g.addon(&a.effects[0], &src, &[5.0], s, [3.3, -8.0], [50.0, 50.0], 1.0).unwrap().unwrap().data(), src.data(), "{s}") }
    }
    #[test]
    fn the_guide_is_right() {
        let guide = include_str!("../../addons/guide.html").replace("\r\n", "\n").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
        // The first block of code after a text of the page.
        let block = |after: &str| { let t = guide.split(after).nth(1).unwrap().split("<pre><code").nth(1).unwrap(); t.split_once('>').unwrap().1.split("</code></pre>").next().unwrap().to_string() };
        for n in crate::script::BUILT { assert!(guide.contains(&format!("<code>{n}")), "{n} is not explained") }
        for d in crate::shortcuts::all().iter().filter(|d| d.id != "DeleteBack") { assert!(guide.contains(&format!("<code>{}</code>", d.id)), "{} is not listed", d.id) }
        let d = dir("guide");
        let (p, o) = scene();
        let python = crate::python::find(None);
        for (lang, file, id) in [(Lang::Python, "addon.py", "id=\"addonpy\""), (Lang::Lua, "addon.lua", "id=\"addonlua\"")] {
            let d = d.join(format!("{lang:?}"));
            std::fs::create_dir_all(&d).unwrap();
            for (f, t) in [(file, block(id)), ("assombrir.wgsl", block("id=\"écrire-un-effet\""))] { std::fs::write(d.join(f), t).unwrap() }
            let a = read(&d).unwrap();
            assert!(a.errors.is_empty() && a.effects.len() == 1 && a.commands.len() == 1, "{:?}", a.errors);
            if lang == Lang::Python && python.is_none() { continue }
            let done = crate::script::run(a.script.as_ref().unwrap(), &a.commands[0].run, &p, &Given { layers: vec![o], frame: 0, params: vec![("frames".into(), 12.0, false)], python: python.clone() }).unwrap();
            assert_eq!(done.project.object(o).unwrap().channels[crate::model::OPACITY].keys.len(), 2);
        }
        std::fs::write(d.join("addon.py"), format!("addon = {{\"id\":\"m\",\"name\":\"M\",{}}}", block("id=\"ajouter-un-menu-circulaire\""))).unwrap();
        let m = read(&d).unwrap();
        assert!(m.errors.is_empty() && m.pies.len() == 1, "{:?}", m.errors);
    }
    #[test]
    fn a_command_is_one_undo_step_and_python_is_asked_about() {
        let d = dir("undo");
        let mut st = Studio::new();
        st.addons.list = vec![read(&create(&d, "L", Lang::Lua).unwrap()).unwrap(), read(&create(&d, "P", Lang::Python).unwrap()).unwrap()];
        st.addons.python = crate::python::find(None);
        let o = st.obj;
        let keys = |st: &Studio| st.project.object(o).unwrap().channels[0].keys.len();
        start(&mut st, "l", "slide-in");
        assert!(st.addons.ask.is_some() && keys(&st) == 0, "it asks first");
        go(&mut st);
        assert!(matches!(&st.addons.ask.as_ref().unwrap().out, Ok(v) if v.len() == 1), "{}", st.status);
        assert_eq!(keys(&st), 2);
        st.undo();
        assert_eq!(keys(&st), 0);
        // One that fails leaves the scene as it was.
        st.addons.list[0].script.as_mut().unwrap().text = "function slide_in() aninim.key(aninim.selected()[1], 'X', 1, 5) error('no') end".into();
        let before = st.project.clone();
        go(&mut st);
        assert!(st.addons.ask.as_ref().unwrap().out.is_err() && st.project == before);
        // Nothing runs in Python before the user said yes.
        start(&mut st, "p", "slide-in");
        assert!(st.addons.ask.as_ref().unwrap().unknown);
        go(&mut st);
        assert!(keys(&st) == 0 && !st.addons.ask.as_ref().unwrap().ran);
        st.prefs.addons_trusted.push(mark(&d.join("p")));
        start(&mut st, "p", "slide-in");
        go(&mut st);
        assert_eq!(keys(&st), if st.addons.python.is_some() { 2 } else { 0 }, "{}", st.status);
    }
}

/// Pictures of the real interface, drawn off screen, to look at without opening the app:
/// `ANINIM_SHOTS=folder cargo test --release shots -- --ignored`. Those whose name starts with
/// `doc-` are the ones of the documentation (folder `doc-images`). `ANINIM_ONLY=word` draws only
/// those with that word in their name, `ANINIM_THEME=Light` (or `Darker`) another theme.
#[cfg(test)]
mod shots {
    use super::*;
    use eframe::{egui_wgpu, wgpu};
    #[test]
    #[ignore]
    fn shots() {
        let out = PathBuf::from(std::env::var("ANINIM_SHOTS").expect("ANINIM_SHOTS: where the pictures go"));
        let Some((device, queue)) = crate::gpu_fx::device_for_tests() else { return };
        let look = std::env::var("ANINIM_THEME").ok().and_then(|n| theme::Theme::ALL.into_iter().find(|t| format!("{t:?}") == n));
        let (w, h) = (1500u32, 950u32);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let shot = |name: &str, st: &mut Studio, menu: Option<egui::Pos2>| {
            if std::env::var("ANINIM_ONLY").is_ok_and(|o| !name.contains(&o)) { return }
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            if let Some(t) = look { st.prefs.theme = t }
            let mut ws = crate::areas::Workspace::new();
            st.prefs.page = ["xsheet", "graph", "compose"].iter().position(|t| name.ends_with(t)).map_or(0, |i| i + 1);
            if let Some(i) = ["interface-tab", "drawing-tab", "viewport-tab", "system-tab", "keys"].iter().position(|t| name.ends_with(t)) { ws.show_tab(i) }
            let mut r = egui_wgpu::Renderer::new(&device, format, None, 1, false);
            let mut last = None;
            for i in 0..40 {
                let mut events = vec![];
                let right = name.contains("right");
                if let Some(q) = menu { if i == 10 { events.push(egui::Event::PointerMoved(q)) } if !name.ends_with("pie") && name != "doc-typed" && (i == 12 || i == 13) { events.push(egui::Event::PointerButton { pos: q, button: if right { egui::PointerButton::Secondary } else { egui::PointerButton::Primary }, pressed: i == 12, modifiers: Default::default() }) } }
                // A page in hand, on its way along the bar.
                if name == "page-drag" && i >= 10 {
                    let q = egui::pos2(380.0 + (i as f32 - 12.0).max(0.0) * 4.6, 31.0);
                    events.push(egui::Event::PointerMoved(q));
                    if i == 11 { events.push(egui::Event::PointerButton { pos: q, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }) }
                }
                // Just after a click on the last page, and one being named.
                if let Some(k) = name.strip_prefix("page-switch-").and_then(|k| k.parse::<usize>().ok()) {
                    if i == 10 { events.push(egui::Event::PointerMoved(egui::pos2(710.0, 31.0))) }
                    if i + k == 40 { ws.go(3, st) }
                }
                if name == "page-name" && i == 20 { ws.rename = Some((0, "Sketch".into(), true)) }
                if name == "right-page" && i >= 20 { events.push(egui::Event::PointerMoved(menu.unwrap() + vec2(60.0, 145.0 + (i - 20) as f32 * 0.2))) }
                // Down to the submenu.
                if name.ends_with("right-cells") && i >= 20 { events.push(egui::Event::PointerMoved(menu.unwrap() + vec2(60.0, if name.starts_with("doc") { 57.0 } else { 150.0 } + (i - 20) as f32 * 0.3))) }
                if name.ends_with("pie") && i == 12 { events.push(egui::Event::Key { key: egui::Key::Q, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }) }
                if name.ends_with("pie") && i == 20 { events.push(egui::Event::PointerMoved(menu.unwrap() + vec2(50.0, 50.0))) }
                use egui::Key;
                if name == "doc-typed" && i >= 16 { if let Some(key) = [Key::S, Key::Y, Key::Num0, Key::Period, Key::Num5].get(i - 16) { events.push(egui::Event::Key { key: *key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }) } }
                // Down to its settings.
                if name == "peg-drawing-tab" { if i == 10 { events.push(egui::Event::PointerMoved(egui::pos2(500.0, 500.0))) } if (12..20).contains(&i) { events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, -2.0), modifiers: Default::default() }) } }
                // Around the cube, then the anchor point to the bottom left corner, then a turn by the round handle.
                if name.starts_with("doc-select") {
                    let hold = |a: egui::Pos2, b: egui::Pos2, from: i32| {
                        let k = i as i32 - from;
                        let q = a + (b - a) * ((k - 1) as f32 / 4.0).clamp(0.0, 1.0);
                        let mut e = vec![];
                        if (0..=6).contains(&k) { e.push(egui::Event::PointerMoved(q)) }
                        if k == 1 || k == 6 { e.push(egui::Event::PointerButton { pos: q, button: egui::PointerButton::Primary, pressed: k == 1, modifiers: Default::default() }) }
                        e
                    };
                    let p = egui::pos2;
                    if name.ends_with("menu") { events.extend(hold(p(650.0, 280.0), p(900.0, 470.0), 10)); events.extend(hold(p(1080.0, 31.0), p(1080.0, 31.0), 25)) }
                    else { events.extend(hold(p(870.0, 280.0), p(1060.0, 460.0), 10)); events.extend(hold(p(963.0, 377.0), p(914.0, 426.0), 18)); events.extend(hold(p(963.0, 302.0), p(985.0, 306.0), 27)) }
                }
                // Along to the line of the cube.
                if name == "doc-xsheet" { if i == 10 { events.push(egui::Event::PointerMoved(egui::pos2(1300.0, 500.0))) } if (12..16).contains(&i) { events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(-192.0, 0.0), modifiers: Default::default() }) } }
                if name == "export-menu" { let q = egui::pos2(1100.0, 257.0); match i { 10 => events.push(egui::Event::PointerMoved(q)), 11 | 12 => events.push(egui::Event::PointerButton { pos: q, button: egui::PointerButton::Primary, pressed: i == 11, modifiers: Default::default() }), _ => {} } }
                let input = egui::RawInput { time: Some(if name.starts_with("page-switch") && i > 25 { 1.25 + (i - 25) as f64 / 60.0 } else { i as f64 * 0.05 }), events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(w as f32, h as f32))), ..Default::default() };
                let o = ctx.run(input, |ctx| { ws.show(ctx, st, &mut |ui, st| crate::app::menu(ui, st, &mut false)); window(ctx, st); crate::timeline::loop_window(ctx, st); crate::panels::export_window(ctx, st); crate::pies::window(ctx, st); crate::pies::follow(ctx, st, &mut ws) });
                for (id, d) in &o.textures_delta.set { r.update_texture(&device, &queue, *id, d) }
                last = Some(ctx.tessellate(o.shapes, o.pixels_per_point));
            }
            let jobs = last.unwrap();
            let sd = egui_wgpu::ScreenDescriptor { size_in_pixels: [w, h], pixels_per_point: 1.0 };
            let tex = device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, view_formats: &[] });
            let view = tex.create_view(&Default::default());
            let mut enc = device.create_command_encoder(&Default::default());
            r.update_buffers(&device, &queue, &mut enc, &jobs, &sd);
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor { label: None, color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })], depth_stencil_attachment: None, timestamp_writes: None, occlusion_query_set: None }).forget_lifetime();
                r.render(&mut pass, &jobs, &sd);
            }
            let row = (w * 4).div_ceil(256) * 256;
            let buf = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (row * h) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
            enc.copy_texture_to_buffer(tex.as_image_copy(), wgpu::ImageCopyBuffer { buffer: &buf, layout: wgpu::ImageDataLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None } }, wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 });
            queue.submit([enc.finish()]);
            buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            device.poll(wgpu::Maintain::Wait);
            let data = buf.slice(..).get_mapped_range();
            let mut p = crate::node_fx::blank(w, h);
            for y in 0..h as usize { p.data_mut()[y * w as usize * 4..][..w as usize * 4].copy_from_slice(&data[y * row as usize..][..w as usize * 4]) }
            for c in p.data_mut().chunks_exact_mut(4) { c[3] = 255 }
            p.save_png(out.join(format!("{name}.png"))).unwrap();
        };
        // Addons as "New addon…" makes them.
        let made = crate::prefs::data_dir().unwrap().join("addon-tests").join("shots");
        let _ = std::fs::remove_dir_all(&made);
        std::fs::create_dir_all(&made).unwrap();
        create(&made, "My addon", Lang::Python).unwrap();
        create(&made, "My Lua addon", Lang::Lua).unwrap();
        let fresh = || {
            let mut st = Studio::new();
            // Every panel in reach, for the pictures of one part of the interface.
            st.prefs.pages = crate::prefs::first_pages();
            st.addons.load(&[Path::new(env!("CARGO_MANIFEST_DIR")).join("../addons"), made.clone()], &[]);
            st.addons.python = Some("C:/Python/python.exe".into());
            st
        };
        use crate::brush_panel::Only::*;
        for (v, n) in [(All, "brushes-all"), (Builtin(1), "brushes-ink"), (Favourites, "brushes-stars")] {
            let mut st = fresh();
            st.brush_ui.only = v;
            st.prefs.brush_favourites = [0, 6, 9, 16, 21, 28].iter().map(|i| crate::brush_panel::key(&st.brushes[*i])).collect();
            st.prefs.pages = crate::prefs::Prefs::default().pages;
            shot(n, &mut st, None)
        }
        let mut st = fresh();
        (st.show_prefs, st.addons.manage) = (true, true);
        shot("manage", &mut st, None);
        let mut st = fresh();
        st.tool = crate::tools::Tool::Rotate;
        st.view.rot = 30.0;
        st.view.freeze();
        (st.view.zoom, st.view.pan) = (0.3, vec2(130.0, -60.0));
        shot("rose", &mut st, None);
        let mut st = fresh();
        start(&mut st, "my-lua-addon", "slide-in");
        shot("command", &mut st, None);
        let mut st = fresh();
        start(&mut st, "my-addon", "slide-in");
        shot("trust", &mut st, None);
        let mut st = fresh();
        shot("menu", &mut st, Some(egui::pos2(201.0, 31.0)));
        // The compositor with an addon's node, and one whose addon is missing.
        let mut st = fresh();
        let o = st.project.columns[0].obj;
        let n = st.project.graph.add_fx(o, crate::node_fx::Kind::Addon(AddonId::of("my-addon/stripes"))).unwrap();
        st.project.graph.add_fx(o, crate::node_fx::Kind::Addon(AddonId::of("gone/effect")));
        st.nodes.sel = vec![n];
        shot("compose", &mut st, None);
        let looped = || {
            let mut st = fresh();
            for f in 0..8 { st.project.new_drawing(0, f); }
            st.sheet.sel = Some(crate::timeline::Sel { col: 0, to: 0, a: 2, b: 5 });
            st
        };
        // Parented layers in the timeline and the Stage panel.
        let mut st = fresh();
        for (i, n) in ["Body", "Arm", "Hand", "Head", "A layer with quite a long name"].iter().enumerate() {
            if i > 0 { st.add_layer([crate::model::LevelKind::Vector, crate::model::LevelKind::Toonz][i % 2]) }
            let o = st.obj;
            st.project.object_mut(o).unwrap().name = n.to_string();
        }
        let ids: Vec<u32> = st.project.columns.iter().map(|c| c.obj).collect();
        for (k, p) in [(1, 0), (2, 1), (3, 0), (4, 0)] { crate::timeline::parent_all(&mut st, &[ids[k]], Some(ids[p])) }
        st.project.add_group(&[ids[1], ids[2]], None);
        st.select_column(3);
        shot("parents", &mut st, None);
        st.prefs.layers = 460.0;
        shot("wide-parents", &mut st, None);
        shot("parents-xsheet", &mut st, None);
        let mut st = looped();
        st.prefs.add_page(crate::prefs::Kind::Compositor);
        shot("right-page", &mut st, Some(egui::pos2(520.0, 31.0)));
        for n in ["page-drag", "page-name", "page-switch-0", "page-switch-1", "page-switch-2", "page-switch-3", "page-switch-4", "page-switch-5", "page-switch-6", "page-switch-7", "page-switch-9", "page-switch-12"] { if n == "page-drag" || n == "page-switch-0" { st = looped(); st.prefs.pages = (0..5).map(|_| crate::prefs::Layout::page(crate::prefs::Kind::Draw)).collect(); for (i, k) in crate::prefs::Kind::FIRST.into_iter().enumerate() { (st.prefs.pages[i].kind, st.prefs.pages[i].name) = (k, k.name().into()) } } shot(n, &mut st, None) }
        shot("right-numbers", &mut looped(), Some(egui::pos2(516.0, 729.0)));
        shot("right-cells", &mut looped(), Some(egui::pos2(484.0, 776.0)));
        let mut st = looped();
        crate::timeline::make_loop(&mut st);
        shot("loop", &mut st, None);
        shot("pie", &mut fresh(), Some(egui::pos2(770.0, 370.0)));
        let mut st = fresh();
        crate::pies::edit(&mut st, None);
        shot("pie-edit", &mut st, None);
        let mut st = fresh();
        st.show_prefs = true;
        shot("prefs", &mut st, None);
        // The highlight colour chosen, and the boxes of the curves.
        let mut st = fresh();
        (st.show_prefs, st.addons.manage, st.prefs.accent) = (true, true, [0x47, 0x72, 0xb3]);
        shot("graph", &mut st, None);
        // The Curve panel without a curve, with a key selected, and with two curves; at the right, then at the bottom.
        let curves = |on: usize, new: bool| {
            let mut st = fresh();
            if new { st.prefs.reset_layout() }
            crate::modifier_panel::sample(&mut st, on);
            st
        };
        for (n, on) in [("none", 0), ("one", 1), ("two", 2)] { shot(&format!("curve-{n}-graph"), &mut curves(on, false), None) }
        shot("curve-new-graph", &mut curves(2, true), None);
        // Handles of a curve, one of them selected alone, being scaled by a number.
        let mut st = fresh();
        crate::modifier_panel::sample(&mut st, 1);
        crate::curve_editor::sample_handles(&mut st);
        shot("handles-graph", &mut st, None);
        // Text being typed on a transparent background, then the document's settings.
        let mut st = fresh();
        st.project.background[3] = 0;
        st.tool = crate::tools::Tool::Type;
        (st.opt.look.size, st.opt.look.bold, st.opt.look.align) = (260.0, true, crate::text_tool::Align::Center);
        let mut t = crate::text_tool::Typing::new((0.0, -40.0));
        t.events(&st.opt.look, &[egui::Event::Text("Voilà".into()), egui::Event::Text("\nAniNim".into())]);
        st.view.text = Some(t);
        shot("text", &mut st, None);
        st.view.text = None;
        st.setup_document();
        shot("clear-setup", &mut st, None);
        // The documentation: the scene `cube.anm`, beside the `app` folder.
        let scene = crate::io::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../cube.anm")).expect("cube.anm");
        let demo = |frame: usize| {
            let mut st = fresh();
            st.project = scene.clone();
            // Its line, or else the highest layer shown.
            let col = (0..scene.columns.len()).rev().find(|&c| scene.object(scene.columns[c].obj).is_some_and(|o| o.name == "LINE")).or_else(|| (0..scene.columns.len()).rev().find(|&c| scene.columns[c].visible)).unwrap();
            (st.col, st.obj, st.frame) = (col, st.project.columns[col].obj, frame);
            st
        };
        // The same with its cube on a peg that moves: the scene itself moves its shading only.
        let moving = |frame: usize| {
            let mut st = demo(frame);
            let p = &mut st.project;
            let peg = p.add_object("Cube".into(), crate::model::ObjKind::Peg);
            // Its colours follow its line already.
            for c in 2..p.columns.len() { let o = p.object_mut(p.columns[c].obj).unwrap(); if o.parent.is_none() { o.parent = Some(peg) } }
            let o = p.object_mut(peg).unwrap();
            for (f, x) in [(0.0, -420.0), (18.0, 0.0), (36.0, 420.0)] { let k = o.channels[0].set_key(f, x); if let Some(k) = o.channels[0].key_mut(k) { k.interp = crate::curve::Interp::Bezier } }
            for (f, a) in [(0.0, -160.0), (18.0, 0.0), (36.0, -160.0)] { o.channels[1].set_key(f, a); }
            st.obj = peg;
            st
        };
        // The whole window is the one of a new install.
        let mut st = demo(18);
        st.prefs.reset_layout();
        shot("doc-interface", &mut st, None);
        // The other themes.
        for (n, t) in [("doc-theme-light", theme::Theme::Light), ("doc-theme-darker", theme::Theme::Darker)] {
            let mut st = demo(18);
            st.prefs.reset_layout();
            st.prefs.theme = t;
            shot(n, &mut st, None);
        }
        let mut st = demo(18);
        (st.view.onion, st.view.marks, st.view.onion_opacity) = (true, [-8, -4, 4, 8].into(), 0.8);
        // The lines of the cube only, over the whole scene behind the light table.
        for c in 1..st.project.columns.len() { st.project.columns[c].onion = c == st.col }
        (st.view.light, st.view.fx) = (true, false);
        shot("doc-onion", &mut st, None);
        st.view.light = false;
        for c in 0..2 { st.project.columns[c].visible = false }
        // Its settings, with a curve of its own.
        st.sheet.onion_open = Some(egui::pos2(600.0, 742.0));
        (st.view.marks, st.view.onion_opacity) = ([-4, -3, -2, -1, 1, 2, 3].into(), 0.35);
        st.view.onion_levels = [(-3, 0.75), (-2, 0.3), (1, 0.8)].into();
        shot("doc-onion-panel", &mut st, None);
        // A drawing before and one after, off their pegs, with the handles of the first.
        let pegs = || { let mut st = demo(18);
        (st.view.onion, st.view.marks, st.view.onion_opacity) = (true, [-8, 8].into(), 0.8);
        for c in 0..2 { st.project.columns[c].visible = false }
        for c in 1..st.project.columns.len() { st.project.columns[c].onion = c == st.col }
        st.set_tool(crate::tools::Tool::OutOfPeg);
        crate::pegs::sample(&mut st); st };
        shot("doc-peg", &mut pegs(), None);
        let mut st = pegs();
        st.show_prefs = true;
        shot("peg-drawing-tab", &mut st, None);
        let mut st = pegs();
        crate::pegs::start_align(&mut st);
        shot("peg-align", &mut st, None);
        // Lines of the cube, turned by a number about a corner of their box.
        let mut st = demo(18);
        for c in 0..2 { st.project.columns[c].visible = false }
        st.view.onion = false;
        st.set_tool(crate::tools::Tool::Select);
        st.opt.select = crate::tools::Region::Rect;
        shot("doc-select-menu", &mut st, None);
        // With room in the options bar, and the anchor point on a corner.
        let mut st = demo(18);
        for c in 0..2 { st.project.columns[c].visible = false }
        st.view.onion = false;
        st.set_tool(crate::tools::Tool::Select);
        st.opt.select = crate::tools::Region::Rect;
        st.prefs.reset_layout();
        shot("doc-select", &mut st, None);
        shot("doc-graph", &mut moving(18), None);
        // The Curve panel, on the cube.
        let mut st = moving(18);
        st.prefs.reset_layout();
        crate::modifier_panel::sample(&mut st, 2);
        shot("doc-curve-graph", &mut st, None);
        shot("doc-xsheet", &mut demo(18), None);
        // Its cube is a group with a shadow after it, folded then unfolded.
        let shadow = crate::node_fx::all().into_iter().find(|k| k.spec().name.contains("Shadow")).unwrap();
        for (name, open) in [("doc-compose", false), ("doc-group-compose", true)] {
            let mut st = demo(18);
            let g = st.project.groups.iter().map(|g| g.obj).find(|&g| st.project.object(g).is_some_and(|o| o.name == "cube")).unwrap();
            let n = st.project.graph.add_fx(g, shadow).unwrap();
            let id = st.project.graph.chain(g).unwrap().layer;
            st.project.graph.fold(id, open);
            st.nodes.sel = vec![if open { id } else { n }];
            shot(name, &mut st, None);
        }
        let mut st = demo(18);
        // Two layers joined by hand, a mode on a layer, and the picture seen closer.
        let (a, b) = { let c = &st.project.columns; (c[c.len() - 1].obj, c[c.len() - 2].obj) };
        let g = &mut st.project.graph;
        g.set_blend(a, 1);
        let j = g.add(crate::node_fx::Kind::Blend, [0.0; 2]);
        let ids = [a, b].map(|o| g.chain(o).unwrap().layer);
        assert!(g.join(j, ids[0], ids[1]));
        st.nodes.sel = vec![j];
        st.nodes.close = (3.0, egui::pos2(0.5, 0.55));
        st.prefs.preview = 420.0;
        shot("blend-compose", &mut st, None);
        // Its nodes up close: a keyed value, an animated one, plain ones, and a blend.
        let mut st = Studio::new();
        let o = st.obj;
        for k in ["Shadow", "Glow", "Transform"] {
            let k = crate::node_fx::all().into_iter().find(|x| x.spec().name.contains(k)).unwrap();
            let n = st.project.graph.add_fx(o, k).unwrap();
            let c = &mut st.project.graph.node_mut(n).unwrap().params;
            c[0].set_key(0.0, 300.0);
            c[1].set_key(5.0, 40.0);
        }
        let at = |st: &Studio, k: usize| { let n = &st.project.graph.nodes[k]; egui::vec2(n.pos[0] + 90.0, n.pos[1] + 90.0) };
        let last = st.project.graph.nodes.len() - 1;
        let mid = at(&st, last - 1);
        st.nodes.look(-mid * 1.4, 1.4);
        shot("nodes-compose", &mut st, None);
        // The right click on the Factor of a blend: animated, with a value tried without a key.
        let mut st = demo(18);
        let o = st.obj;
        let b = st.project.graph.add_fx(o, crate::node_fx::Kind::Blend).unwrap();
        let c = &mut st.project.graph.node_mut(b).unwrap().params[0];
        for (f, v) in [(0.0, 100.0), (30.0, 40.0)] { c.set_key(f, v); }
        c.put(18.0, 35.0, false);
        let inside: Vec<u32> = st.project.groups.iter().map(|g| st.project.graph.chain(g.obj).unwrap().layer).collect();
        for id in inside { st.project.graph.fold(id, true) }
        let q = crate::node_editor::in_pos(&st.project.graph, st.project.graph.node(b).unwrap(), 3).to_vec2() + vec2(90.0, 0.0);
        st.nodes.look(-q * 1.6, 1.6);
        shot("doc-key-right-compose", &mut st, Some(egui::pos2(600.0, 384.0)));
        let mut st = demo(18);
        st.sheet.sel = Some(crate::timeline::Sel { col: 5, to: 5, a: 4, b: 9 });
        shot("doc-right-numbers", &mut st, Some(egui::pos2(580.0, 729.0)));
        let mut st = demo(18);
        st.sheet.sel = Some(crate::timeline::Sel { col: 5, to: 5, a: 0, b: 17 });
        crate::timeline::make_loop(&mut st);
        shot("doc-loop", &mut st, None);
        shot("doc-pie", &mut demo(18), Some(egui::pos2(770.0, 370.0)));
        let mut st = demo(18);
        start(&mut st, "my-lua-addon", "slide-in");
        shot("doc-command", &mut st, None);
        let mut st = demo(18);
        start(&mut st, "my-addon", "slide-in");
        shot("doc-trust", &mut st, None);
        let saved = made.join("cube.anm");
        let _ = crate::io::save(&demo(18).project, &saved);
        let mut st = demo(18);
        st.prefs.recent = vec![saved.clone()];
        st.setup = Some(crate::dialogs::Setup::of(&st.project, crate::dialogs::Purpose::Splash));
        shot("doc-splash", &mut st, None);
        let mut st = demo(18);
        st.setup_document();
        shot("doc-setup", &mut st, None);
        shot("doc-right-layer", &mut demo(18), Some(egui::pos2(150.0, 872.0)));
        shot("doc-blend", &mut demo(18), Some(egui::pos2(258.0, 808.0)));
        let mut st = demo(18);
        st.sheet.sel = Some(crate::timeline::Sel { col: 5, to: 5, a: 0, b: 7 });
        shot("doc-right-cells", &mut st, Some(egui::pos2(484.0, 872.0)));
        let mut st = demo(18);
        st.prefs.labels = true;
        shot("doc-tools", &mut st, None);
        let mut st = demo(18);
        st.brush_ui.window = Some(st.brush_index());
        shot("doc-brush", &mut st, None);
        let mut st = demo(18);
        (st.view.light, st.view.fx) = (true, false);
        shot("doc-light", &mut st, None);
        let mut st = moving(18);
        st.set_tool(crate::tools::Tool::Animate);
        shot("doc-animate", &mut st, None);
        // S, Y, 0.5 typed; then the two curves of a size, together up to the middle of the shot.
        shot("doc-typed", &mut st, Some(egui::pos2(890.0, 420.0)));
        let mut st = moving(18);
        let o = st.obj;
        for (f, x, y) in [(0.0, 100.0, 100.0), (18.0, 160.0, 160.0), (36.0, 160.0, 70.0)] { for (c, v) in [(crate::model::SCALE_X, x), (crate::model::SCALE_Y, y)] { st.project.object_mut(o).unwrap().channels[c].set_key(f, v); } }
        for c in 0..2 { st.project.object_mut(o).unwrap().channels[c].visible = false }
        shot("doc-scales-graph", &mut st, None);
        shot("doc-add-compose", &mut demo(18), Some(egui::pos2(393.0, 83.0)));
        let mut st = demo(18);
        st.ask_export();
        if let Some(o) = &mut st.export { (o.format, o.path) = (crate::io::Format::Mp4, "C:/Users/Public/Videos/cube.mp4".into()) }
        shot("doc-export", &mut st, None);
        for (name, format, wide) in [("video", crate::io::Format::Mp4, true), ("pictures", crate::io::Format::PngSequence, true), ("clear", crate::io::Format::Gif, false)] {
            let mut st = demo(18);
            st.ask_export();
            if let Some(o) = &mut st.export { (o.format, o.advanced, o.transparent, o.frames, o.path) = (format, wide, true, crate::io::Frames::Custom(12, 36), format!("C:/Users/Public/Videos/cube.{}", format.ext()).into()) }
            shot(&format!("export-{name}"), &mut st, None);
        }
        let mut st = demo(18);
        st.ask_export();
        shot("export-menu", &mut st, None);
        let mut st = demo(18);
        st.ask_export();
        st.last_export = st.export.take();
        st.exported = Some(Ok(String::new()));
        shot("export-done", &mut st, None);
        let mut st = demo(18);
        st.show_prefs = true;
        shot("doc-prefs", &mut st, None);
        for t in ["drawing-tab", "viewport-tab", "system-tab"] { let mut st = demo(18); st.show_prefs = true; shot(t, &mut st, None) }
        let kept = made.join("autosave");
        for (n, name) in ["Untitled"].iter().enumerate() {
            let d = kept.join(n.to_string());
            let _ = std::fs::create_dir_all(&d);
            let _ = std::fs::copy(&saved, d.join("scene.anm"));
            let _ = std::fs::write(d.join("about.json"), format!(r#"{{"name":"{name}","path":null}}"#));
        }
        let mut st = demo(18);
        st.auto.start(kept);
        st.recover = true;
        shot("doc-recover", &mut st, None);
        let mut st = demo(18);
        (st.brush_ui.window, st.brush_ui.tab, st.view.tilt) = (Some(st.brush_index()), crate::brush_panel::Tab::Dynamics, Some([20.0, 25.0]));
        shot("tilt", &mut st, None);
        let mut st = demo(18);
        crate::pies::make(&mut st, "");
        shot("new-pie-edit", &mut st, None);
        let mut st = demo(18);
        st.show_prefs = true;
        shot("doc-keys", &mut st, None);
        let mut st = demo(18);
        crate::pies::edit(&mut st, None);
        shot("doc-pies", &mut st, None);
        for (name, window, names, circle, buttons, corners) in [
            ("doc-pie-look", true, crate::pies::Names::Pointed, 80, 125, 45), ("doc-icons-pie", false, crate::pies::Names::Pointed, 80, 125, 45),
            ("small-pie", false, crate::pies::Names::Always, 50, 100, 75), ("large-pie", false, crate::pies::Names::Always, 200, 175, 0), ("large-pie-look", true, crate::pies::Names::Always, 200, 100, 100),
        ] {
            let mut st = demo(18);
            crate::pies::sample_look(&mut st, window, names, circle, buttons, corners);
            shot(name, &mut st, (!window).then_some(egui::pos2(770.0, 370.0)));
        }
        shot("doc-menu", &mut demo(18), Some(egui::pos2(201.0, 31.0)));
        shot("doc-window-menu", &mut demo(18), Some(egui::pos2(274.0, 31.0)));
        let photo = || {
            let mut st = demo(18);
            let v = crate::render::render_frame(&st.project, 18, 0.5, true);
            st.set_color([212, 92, 72, 180]);
            st.pal.reference.set("forest.png".into(), &v);
            st.prefs.close(crate::areas::Side::Brushes);
            st
        };
        let tall = |st: &mut Studio| { st.prefs.now().heights[0] = 1.0 };
        let mut st = photo(); tall(&mut st);
        shot("doc-color-simple", &mut st, None);
        let mut st = photo(); tall(&mut st);
        st.prefs.color_advanced = true;
        shot("doc-color-advanced", &mut st, None);
        let mut st = photo();
        st.pal.reference.window = true;
        shot("reference", &mut st, None);
        let mut st = demo(18); st.prefs.close(crate::areas::Side::Brushes);
        shot("color-empty", &mut st, None);
        let mut st = demo(18); st.prefs.close(crate::areas::Side::Brushes); st.add_layer(crate::model::LevelKind::Toonz);
        shot("color-styles", &mut st, None);
        st.prefs.color_reference = false;
        st.prefs.color_advanced = true;
        shot("color-bare", &mut st, None);
        // Colours over time: a few styles, two of them selected, one with its curves shown.
        let keyed = || {
            let mut st = demo(18);
            st.prefs.close(crate::areas::Side::Brushes);
            st.prefs.color_reference = false;
            st.add_layer(crate::model::LevelKind::Toonz);
            let c = st.col;
            if let Some(p) = st.palette_mut() { *p = vec![[30, 30, 34, 255], [212, 92, 72, 255], [255, 200, 90, 255], [90, 150, 210, 255], [120, 180, 110, 255]] }
            st.frame = 0; st.click_style(1, false, false);
            st.project.key_style(c, 1, 0);
            for (f, k) in [(8, [250, 190, 70, 255]), (16, [70, 90, 200, 255])] { st.frame = f; st.set_color(k); st.project.key_style(c, 1, f) }
            st.project.key_style(c, 3, 8);
            st.frame = 8;
            st.follow_style();
            st.click_style(3, true, false);
            st
        };
        shot("style-keys", &mut keyed(), None);
        shot("style-right", &mut keyed(), Some(egui::pos2(130.0, 200.0)));
        let mut st = keyed();
        st.click_style(1, false, false);
        st.show_style_curves(1);
        shot("style-curves", &mut st, None);
        let mut st = demo(18); st.prefs.color_reference = false; st.prefs.now().bottom = 200.0;
        shot("glued", &mut st, None);
        // The effects themselves, on the cube alone.
        let mut p = scene.clone();
        p.background = [255; 4];
        for c in 0..2 { p.columns[c].visible = false }
        let cube = |p: &crate::model::Project, name: &str| {
            let v = crate::render::render_frame(p, 0, 1.0, true);
            v.clone_rect(tiny_skia::IntRect::from_xywh(690, 725, 480, 300).unwrap()).unwrap().save_png(out.join(name)).unwrap()
        };
        cube(&p, "fx-none.png");
        for a in &st.addons.list { for e in &a.effects {
            let mut q = p.clone();
            for c in 2..p.columns.len() { q.graph.add_fx(p.columns[c].obj, crate::node_fx::Kind::Addon(AddonId::of(&e.key))); }
            cube(&q, &format!("fx-{}.png", e.key.replace('/', "-")));
        } }
    }
}

//! Pies, given by addons or made by the user: commands around the pointer while a key is held. Which commands and
//! which key are the user's to change, in the Pies window, and so is the look of each one.
use crate::app::Studio;
use crate::widgets::List;
use crate::areas::Workspace;
use crate::icon_data as ic;
use crate::icons::{self, Icon};
use crate::shortcuts::{self, Action, Binding};
use crate::{theme, widgets};
use eframe::egui::{self, pos2, vec2, Align, Color32, Event, FontId, Key, Order, Painter, PointerButton, Pos2, Rect, Sense, Stroke, Ui};
use serde::{Deserialize, Serialize};

pub const MAX: usize = 8;
/// From the centre to the commands, and the part around the centre that chooses nothing.
const REACH: f32 = 112.0;
const DEAD: f32 = 24.0;
const HIGH: f32 = 32.0;
/// The ring at the centre: the same size whatever the size of the circle.
const RING: f32 = 17.0;
/// A key let go sooner than this, without moving, leaves the menu open to be clicked.
const TAP: f64 = 0.25;

/// A pie as its addon gives it. `id` is `addon/menu`.
#[derive(Clone)]
pub struct Pie { pub id: String, pub name: String, pub hint: String, key: Option<Binding>, items: Vec<String> }
impl Pie {
    pub fn new(addon: &str, id: &str, name: &str, hint: &str, key: &str, items: &[String]) -> Result<Pie, String> {
        let key = if key.trim().is_empty() { None } else { Some(Binding::parse(key).ok_or(format!("key {key:?}: write it as \"Q\" or \"Shift + Q\""))?) };
        if items.is_empty() || items.len() > MAX { return Err(format!("items: from 1 to {MAX}")) }
        let defs = shortcuts::all();
        // An addon's command may come from another addon, and a brush from this computer only.
        if let Some(x) = items.iter().find(|x| !x.is_empty() && !x.contains('/') && !x.starts_with(BRUSH) && !defs.iter().any(|d| d.id == **x)) { return Err(format!("there is no command {x:?}")) }
        Ok(Pie { id: format!("{addon}/{id}"), name: name.into(), hint: hint.into(), key, items: items.to_vec() })
    }
}
/// What the user changed in a menu: nothing kept for what is as the addon gives it.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice { key: Option<String>, items: Option<Vec<String>>, style: Option<Style> }
/// A menu the user made: what it holds and its key are in its `Choice`, as for the others.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Own { id: String, name: String }
/// When the names of the commands show.
#[derive(Clone, Copy, Default, PartialEq, Debug, Serialize, Deserialize)]
pub enum Names { #[default] Always, Pointed, Never }
/// How a pie looks, chosen in the Pies window. Sizes are percentages; `corners` goes
/// from square buttons to fully round ones.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Style { names: Names, shortcuts: bool, circle: usize, buttons: usize, corners: usize, ring: bool }
impl Default for Style { fn default() -> Style { Style { names: Names::Always, shortcuts: true, circle: 100, buttons: 100, corners: 75, ring: true } } }
const CIRCLE: std::ops::RangeInclusive<usize> = 50..=200;
const BUTTONS: std::ops::RangeInclusive<usize> = 75..=175;
/// Places of a new menu, all empty.
const FRESH: usize = 4;
const BRUSH: &str = "brush:";

struct Open { items: Vec<String>, style: Style, from: Pos2, center: Pos2, key: Key, since: f64, held: bool }
struct Edit { id: String, slot: usize, find: String, wait: bool, drag: Option<usize>, group: usize, sure: bool, name: bool, style: bool }
/// A command dragged from the list onto a place.
struct Item(String);
#[derive(Default)]
pub struct State { open: Option<Open>, edit: Option<Edit> }
impl State {
    /// The keyboard is taken.
    pub fn busy(&self) -> bool { self.open.is_some() || self.edit.as_ref().is_some_and(|e| e.wait) }
}

/// Every menu of the addons in use, deleted or not.
fn given(st: &Studio) -> impl Iterator<Item = &Pie> { st.addons.list.iter().filter(|a| !st.prefs.addons_off.contains(&a.id)).flat_map(|a| &a.pies) }
/// The menus of the addons in use that were not deleted, then the user's own.
pub fn list(st: &Studio) -> Vec<Pie> {
    given(st).filter(|p| !st.prefs.gone_pies.contains(&p.id)).cloned()
        .chain(st.prefs.own_pies.iter().map(|o| Pie { id: o.id.clone(), name: if o.name.trim().is_empty() { "Untitled".into() } else { o.name.clone() }, hint: String::new(), key: None, items: vec![String::new(); FRESH] })).collect()
}
/// A new menu of the user's, with empty places. Returns its identifier (never an addon's: those have a `/`).
fn create(st: &mut Studio) -> String {
    let free = |f: &dyn Fn(usize) -> String, used: &dyn Fn(&str) -> bool| (1..).map(f).find(|t| !used(t)).unwrap_or_default();
    let own = &st.prefs.own_pies;
    let id = free(&|n| format!("own:{n}"), &|t| own.iter().any(|o| o.id == t));
    let name = free(&|n| if n == 1 { "My pie".into() } else { format!("My pie {n}") }, &|t| own.iter().any(|o| o.name == t));
    st.prefs.pies.remove(&id);
    st.prefs.own_pies.push(Own { id: id.clone(), name });
    id
}
/// A menu of the user's goes for good. One of an addon is only put aside, as it was: its file still gives it.
fn delete(st: &mut Studio, id: &str) {
    if given(st).any(|p| p.id == id) { if !st.prefs.gone_pies.iter().any(|g| g == id) { st.prefs.gone_pies.push(id.into()) } return }
    st.prefs.own_pies.retain(|o| o.id != id);
    st.prefs.pies.remove(id);
}
/// Bring back a deleted menu of an addon. Its key stays with whoever took it since.
fn restore(st: &mut Studio, p: &Pie) {
    st.prefs.gone_pies.retain(|g| *g != p.id);
    let k = key(st, p);
    if let Err(t) = set_key(st, p, k) { let _ = set_key(st, p, None); st.status = format!("{} is back without a key. {t}", p.name) }
}
fn key(st: &Studio, p: &Pie) -> Option<Binding> {
    match st.prefs.pies.get(&p.id).and_then(|c| c.key.as_ref()) { Some(t) if t.is_empty() => None, Some(t) => Binding::parse(t).or(p.key), None => p.key }
}
fn items(st: &Studio, p: &Pie) -> Vec<String> {
    let mut v = st.prefs.pies.get(&p.id).and_then(|c| c.items.clone()).unwrap_or_else(|| p.items.clone());
    v.truncate(MAX);
    v
}
fn set_items(st: &mut Studio, p: &Pie, v: Vec<String>) {
    let c = st.prefs.pies.entry(p.id.clone()).or_default();
    c.items = (v != p.items).then_some(v);
    tidy(st, p);
}
/// The look of a pie. Until 0.2.12 there was one for all of them: it stays that of every pie whose own
/// look was never changed.
fn style(st: &Studio, id: &str) -> Style { st.prefs.pies.get(id).and_then(|c| c.style.clone()).unwrap_or_else(|| st.prefs.pie_style.clone()) }
fn set_style(st: &mut Studio, p: &Pie, s: Style) {
    let c = st.prefs.pies.entry(p.id.clone()).or_default();
    c.style = (s != st.prefs.pie_style).then_some(s);
    tidy(st, p);
}
fn tidy(st: &mut Studio, p: &Pie) { if st.prefs.pies.get(&p.id) == Some(&Choice::default()) { st.prefs.pies.remove(&p.id); } }
/// The command of the app that has this shortcut.
fn taken(st: &Studio, b: Binding) -> Option<String> { shortcuts::all().into_iter().find(|d| st.prefs.keys.get(d) == Some(b)).map(|d| d.name) }
/// Give a menu its key, or say who has it already.
fn set_key(st: &mut Studio, p: &Pie, b: Option<Binding>) -> Result<(), String> {
    if let Some(b) = b {
        let other = list(st).into_iter().find(|q| q.id != p.id && key(st, q) == Some(b)).map(|q| format!("the {} pie", q.name));
        if let Some(n) = taken(st, b).or(other) { return Err(format!("{} is already used by {n}.", b.label())) }
    }
    let c = st.prefs.pies.entry(p.id.clone()).or_default();
    c.key = (b != p.key).then(|| b.map_or(String::new(), |b| b.text()));
    tidy(st, p);
    Ok(())
}

// ---------------------------------------------------------------- what an item is

struct Look { icon: &'static Icon, name: String, hint: String, on: bool, usable: bool }
fn look(st: &Studio, defs: &[shortcuts::Def], item: &str) -> Look {
    let no = |name: String| Look { icon: &ic::ERROR, name, hint: String::new(), on: false, usable: false };
    if item.is_empty() { return Look { icon: &ic::ADD, name: "Empty".into(), hint: String::new(), on: false, usable: false } }
    if let Some(n) = item.strip_prefix(BRUSH) {
        return match st.brushes.iter().position(|b| b.name == n) { Some(i) => Look { icon: &ic::BRUSH_DATA, name: n.into(), hint: String::new(), on: st.brush_index() == i, usable: true }, None => no(n.into()) };
    }
    if let Some((a, c)) = item.split_once('/') {
        let found = st.addons.list.iter().find(|x| x.id == a && !st.prefs.addons_off.contains(&x.id)).and_then(|x| x.commands.iter().find(|x| x.id == c));
        return match found { Some(c) => Look { icon: &ic::PLAY, name: c.name.clone(), hint: String::new(), on: false, usable: true }, None => no(item.into()) };
    }
    let Some(d) = defs.iter().find(|d| d.id == item) else { return no(item.into()) };
    let usable = match d.action { Action::Tool(t) => t.works_on(st.active_kind()), _ => true };
    Look { icon: d.action.icon(), name: d.name.clone(), hint: st.prefs.keys.get(d).map_or(String::new(), |b| b.label()), on: d.action.active(st), usable }
}
fn run(st: &mut Studio, ws: &mut Workspace, item: &str) {
    if let Some(n) = item.strip_prefix(BRUSH) { if let Some(i) = st.brushes.iter().position(|b| b.name == n) { crate::brush_panel::pick(st, i) } return }
    if let Some((a, c)) = item.split_once('/') { let (a, c) = (a.to_string(), c.to_string()); return crate::addons::start(st, &a, &c) }
    let defs = shortcuts::all();
    let Some(d) = defs.iter().find(|d| d.id == item) else { return };
    if look(st, &defs, item).usable { shortcuts::perform(d.action, st, ws) } else { st.status = format!("{} does not work on this layer", d.name) }
}

// ---------------------------------------------------------------- drawing

/// Direction of a slot: the first at the top, then clockwise.
fn way(i: usize, n: usize) -> egui::Vec2 { let a = i as f32 / n as f32 * std::f32::consts::TAU; vec2(a.sin(), -a.cos()) }
/// The measures of a menu, from its style.
struct Dims { reach: f32, dead: f32, high: f32, k: f32, corners: f32, names: Names, shortcuts: bool, ring: bool }
impl Dims {
    /// `zoom` draws all of it smaller, for the window that changes the menus.
    fn new(s: &Style, zoom: f32) -> Dims {
        let of = |v: usize, r: std::ops::RangeInclusive<usize>| v.clamp(*r.start(), *r.end()) as f32 / 100.0;
        let (circle, k) = (of(s.circle, CIRCLE), of(s.buttons, BUTTONS) * zoom);
        let (reach, high) = (REACH * circle * zoom, HIGH * k);
        // Icons alone are all on the circle: it stays large enough for eight of them side by side.
        let reach = if s.names == Names::Always { reach } else { reach.max(high * 1.5) };
        Dims { reach, dead: (DEAD * circle).max(RING + 1.0) * zoom, high, k, corners: s.corners.min(100) as f32 / 100.0, names: s.names, shortcuts: s.shortcuts, ring: s.ring }
    }
    fn corner(&self, r: Rect) -> f32 { r.height() / 2.0 * self.corners }
    // Whole half points: moving a size never fills the font's texture.
    fn font(&self) -> FontId { FontId::proportional((12.5 * self.k * 2.0).round() / 2.0) }
    fn small(&self) -> FontId { FontId::proportional((10.5 * self.k * 2.0).round() / 2.0) }
    fn hint<'a>(&self, l: &'a Look) -> &'a str { if self.shortcuts { &l.hint } else { "" } }
    /// Width of the name and the shortcut of a command.
    fn text(&self, p: &Painter, l: &Look) -> f32 {
        let hint = self.hint(l);
        p.layout_no_wrap(cut(&l.name), self.font(), theme::text()).size().x + if hint.is_empty() { 0.0 } else { p.layout_no_wrap(hint.into(), self.small(), theme::dim()).size().x + 10.0 * self.k }
    }
    /// The slot in this direction from the centre, None close to it.
    fn towards(&self, d: egui::Vec2, n: usize) -> Option<usize> {
        if n == 0 || d.length() < self.dead { return None }
        let k = d.x.atan2(-d.y) / std::f32::consts::TAU * n as f32;
        Some((k.round() as i64).rem_euclid(n as i64) as usize)
    }
    /// Height of each slot from the centre, from the top one to the lowest. Named commands are wide:
    /// on a small circle they are moved apart, up and down, so that none covers another.
    fn heights(&self, n: usize) -> Vec<f32> {
        let mut y: Vec<f32> = (0..=n / 2).map(|i| way(i, n).y * self.reach).collect();
        if self.names != Names::Always || n < 2 { return y }
        let gap = self.high + 0.5 * self.k;
        let mut mid = (0..y.len()).min_by(|a, b| y[*a].abs().total_cmp(&y[*b].abs())).unwrap_or(0);
        let mut top = mid;
        // Two as close to the centre as each other: moved by as much.
        if n % 4 == 2 { (top, mid) = (n / 4, n / 4 + 1); let h = y[mid].abs().max(gap / 2.0); (y[top], y[mid]) = (-h, h) }
        for i in (0..top).rev() { y[i] = y[i].min(y[i + 1] - gap) }
        for i in mid + 1..y.len() { y[i] = y[i].max(y[i - 1] + gap) }
        y
    }
    /// Where each command goes around the centre.
    fn places(&self, p: &Painter, c: Pos2, l: &[Look]) -> Vec<Rect> {
        let n = l.len();
        let y = self.heights(n);
        l.iter().enumerate().map(|(i, k)| {
            let d = way(i, n);
            let q = c + vec2(d.x * self.reach, y[i.min(n - i)]);
            if self.names != Names::Always { return Rect::from_center_size(q, vec2(self.high, self.high)) }
            let size = vec2(self.text(p, k) + 44.0 * self.k, self.high);
            // The sides grow outwards; the top and the bottom are centred.
            let x = if d.x > 0.2 { q.x } else if d.x < -0.2 { q.x - size.x } else { q.x - size.x / 2.0 };
            Rect::from_min_size(pos2(x, q.y - self.high / 2.0), size)
        }).collect()
    }
    /// Where the name of a command pointed at goes when it shows only then: outside the circle.
    fn tag(&self, p: &Painter, r: Rect, i: usize, l: &[Look]) -> Rect {
        let (d, size, gap) = (way(i, l.len()), vec2(self.text(p, &l[i]) + 20.0 * self.k, 24.0 * self.k), 5.0 * self.k);
        let q = if d.x > 0.2 { pos2(r.max.x + gap, r.center().y - size.y / 2.0) } else if d.x < -0.2 { pos2(r.min.x - gap - size.x, r.center().y - size.y / 2.0) }
            else { pos2(r.center().x - size.x / 2.0, if d.y < 0.0 { r.min.y - gap - size.y } else { r.max.y + gap }) };
        Rect::from_min_size(q, size)
    }
    /// Half of the room the whole menu takes, whatever is pointed at.
    fn room(&self, p: &Painter, l: &[Look]) -> egui::Vec2 {
        let at = self.places(p, Pos2::ZERO, l);
        let tags: Vec<Rect> = if self.names == Names::Pointed { at.iter().enumerate().map(|(i, r)| self.tag(p, *r, i, l)).collect() } else { vec![] };
        at.iter().chain(&tags).fold(vec2(self.reach, self.reach), |m, r| vec2(m.x.max(r.max.x).max(-r.min.x), m.y.max(r.max.y).max(-r.min.y)))
    }
    /// The name of a command, and its shortcut at the right end of `r`.
    fn write(&self, p: &Painter, r: Rect, x: f32, l: &Look, ink: Color32, hot: bool) {
        let g = p.layout_no_wrap(cut(&l.name), self.font(), ink);
        p.galley(pos2(r.min.x + x, r.center().y - g.size().y / 2.0), g, ink);
        let hint = self.hint(l);
        if !hint.is_empty() { p.text(pos2(r.max.x - 11.0 * self.k, r.center().y), egui::Align2::RIGHT_CENTER, hint, self.small(), if hot { ink } else { theme::dim() }); }
    }
    fn paint(&self, p: &Painter, c: Pos2, l: &[Look], at: &[Rect], hot: Option<usize>) {
        let hot = hot.filter(|i| *i < l.len());
        if self.ring {
            let (r, w) = (11.0, 4.0);
            p.circle(c, RING, theme::panel(), Stroke::new(1.0_f32, theme::edge()));
            p.circle_stroke(c, r, Stroke::new(w, theme::widget()));
            if let Some(i) = hot {
                // The part of the ring that points at the command.
                let (mid, half) = (i as f32 / l.len() as f32 * std::f32::consts::TAU, std::f32::consts::PI / l.len() as f32);
                let arc = (0..=12).map(|k| { let a = mid - half + 2.0 * half * k as f32 / 12.0; c + vec2(a.sin(), -a.cos()) * r }).collect();
                p.add(egui::Shape::line(arc, Stroke::new(w, theme::accent_hot())));
            }
        }
        let named = self.names == Names::Always;
        for (i, (k, r)) in l.iter().zip(at).enumerate() {
            let hot = hot == Some(i);
            let fill = if hot { theme::accent() } else if k.on { theme::widget() } else { theme::panel() };
            p.rect(*r, self.corner(*r), fill, Stroke::new(1.0_f32, if hot { theme::accent_hot() } else if k.on { theme::accent() } else { theme::edge() }));
            let ink = if hot { theme::on_accent() } else if k.usable { theme::text() } else { theme::off() };
            icons::paint(p, if named { pos2(r.min.x + 19.0 * self.k, r.center().y) } else { r.center() }, 17.0 * self.k, k.icon, ink);
            if named { self.write(p, *r, 33.0 * self.k, k, ink, hot) }
        }
        // Over the others.
        if let Some(i) = hot.filter(|_| self.names == Names::Pointed) {
            let r = self.tag(p, at[i], i, l);
            p.rect(r, self.corner(r), theme::panel(), Stroke::new(1.0_f32, theme::edge()));
            self.write(p, r, 10.0 * self.k, &l[i], if l[i].usable { theme::text() } else { theme::off() }, false);
        }
    }
}
fn cut(s: &str) -> String { if s.chars().count() > 24 { s.chars().take(23).chain(['…']).collect() } else { s.into() } }
fn font() -> FontId { FontId::proportional(12.5) }
fn small() -> FontId { FontId::proportional(10.5) }

// ---------------------------------------------------------------- opened with its key

/// Opens the menu whose key was pressed, and runs what is chosen in it.
pub fn follow(ctx: &egui::Context, st: &mut Studio, ws: &mut Workspace) {
    if st.pie.open.is_some() { return show(ctx, st, ws) }
    if ctx.wants_keyboard_input() || st.modal() || ws.capturing() || st.view.busy() || ctx.input(|i| i.pointer.any_down()) { return }
    let Some((pie, b)) = list(st).into_iter().filter_map(|p| { let b = key(st, &p)?; Some((p, b)) })
        .find(|(_, b)| ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { key, pressed: true, repeat: false, modifiers, .. } if b.matches(*key, modifiers))))) else { return };
    // A command given this key since then keeps it.
    if taken(st, b).is_some() { return }
    ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Key { key, pressed: true, .. } if *key == b.key)));
    let all = ctx.screen_rect();
    let from = ctx.input(|i| i.pointer.latest_pos()).filter(|q| all.contains(*q)).unwrap_or(all.center());
    // Whole on the screen, even opened near an edge.
    let room = |lo: f32, hi: f32, v: f32, m: f32| if hi - lo > 2.0 * m { v.clamp(lo + m, hi - m) } else { (lo + hi) / 2.0 };
    let v = items(st, &pie);
    let defs = shortcuts::all();
    let looks: Vec<Look> = v.iter().map(|x| look(st, &defs, x)).collect();
    let p = ctx.layer_painter(egui::LayerId::new(Order::Foreground, egui::Id::new("pie measure")));
    let style = style(st, &pie.id);
    let d = Dims::new(&style, 1.0);
    let half = d.room(&p, &looks);
    let center = pos2(room(all.min.x, all.max.x, from.x, half.x + 6.0), room(all.min.y, all.max.y, from.y, half.y.max(d.reach + d.high)));
    st.pie.open = Some(Open { items: v, style, from, center, key: b.key, since: ctx.input(|i| i.time), held: true });
    st.sizing = None;
    show(ctx, st, ws);
    ctx.request_repaint();
}
fn show(ctx: &egui::Context, st: &mut Studio, ws: &mut Workspace) {
    let Some(mut o) = st.pie.open.take() else { return };
    let defs = shortcuts::all();
    let looks: Vec<Look> = o.items.iter().map(|x| look(st, &defs, x)).collect();
    let n = looks.len();
    let d = Dims::new(&o.style, 1.0);
    let mut hot = None;
    egui::Area::new(egui::Id::new("pie")).order(Order::Foreground).fixed_pos(ctx.screen_rect().min).constrain(false).show(ctx, |ui| {
        // All of the window: nothing under the menu feels the pointer.
        let (r, _) = ui.allocate_exact_size(ctx.screen_rect().size(), Sense::click_and_drag());
        let p = ui.painter_at(r);
        let at = d.places(&p, o.center, &looks);
        let q = ctx.input(|i| i.pointer.latest_pos());
        hot = q.and_then(|q| at.iter().position(|r| r.contains(q)).or_else(|| d.towards(q - if o.held { o.from } else { o.center }, n))).filter(|i| !o.items[*i].is_empty());
        d.paint(&p, o.center, &looks, &at, hot);
        ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
    });
    let (down, again, esc, click, right, focused, now) = ctx.input(|i| (
        i.key_down(o.key), i.events.iter().any(|e| matches!(e, Event::Key { key, pressed: true, repeat: false, .. } if *key == o.key)), i.key_pressed(Key::Escape),
        i.pointer.button_pressed(PointerButton::Primary), i.pointer.button_pressed(PointerButton::Secondary), i.focused, i.time,
    ));
    ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Key { .. })));
    if esc || right || !focused { return }
    let mut pick = click;
    if o.held && !down {
        if hot.is_none() && now - o.since < TAP { o.held = false } else { pick = true }
    } else if !o.held && again { return }
    if pick { if let Some(i) = hot { run(st, ws, &o.items[i]) } return }
    st.pie.open = Some(o);
    ctx.request_repaint();
}

// ---------------------------------------------------------------- the user's own choice

impl Edit { fn on(id: &str) -> Edit { Edit { id: id.into(), slot: 0, find: String::new(), wait: false, drag: None, group: 0, sure: false, name: false, style: false } } }
/// Open the window that changes the menus, on this one.
pub fn edit(st: &mut Studio, id: Option<&str>) {
    let l = list(st);
    let first = l.iter().find(|p| id.is_none_or(|i| i == p.id)).or(l.first()).map_or(String::new(), |p| p.id.clone());
    st.pie.edit = Some(Edit::on(&first));
}
/// Make a pie that looks like this one, and open the window on it, its name ready to be typed.
pub fn make(st: &mut Studio, like: &str) {
    let look = style(st, like);
    let id = create(st);
    if let Some(p) = list(st).iter().find(|p| p.id == id) { set_style(st, p, look) }
    st.pie.edit = Some(Edit { name: true, ..Edit::on(&id) })
}
/// A command for the place chosen. When that place was empty, the next empty one is chosen after it.
fn put(v: &mut [String], e: &mut Edit, x: &str) {
    let n = v.len();
    let Some(s) = v.get_mut(e.slot) else { return };
    let empty = s.is_empty();
    *s = x.into();
    if empty { if let Some(i) = (1..n).map(|k| (e.slot + k) % n).find(|i| v[*i].is_empty()) { e.slot = i } }
}
const SIDE: f32 = 200.0;
const MIDDLE: f32 = 440.0;
const RIGHT: f32 = 280.0;
const GAP: f32 = 16.0;
/// Under this, all of it holds on the smallest window.
const TALL: f32 = 440.0;
pub fn window(ctx: &egui::Context, st: &mut Studio) {
    let Some(mut e) = st.pie.edit.take() else { return };
    let pies = list(st);
    let pie = pies.iter().find(|p| p.id == e.id).or(pies.first()).cloned();
    if let Some(p) = &pie { e.id = p.id.clone() }
    if e.wait {
        if let (Some(p), Some(b)) = (&pie, shortcuts::capture(ctx)) {
            e.wait = false;
            if let Some(b) = b { st.status = match set_key(st, p, Some(b)) { Ok(()) => format!("{} opens with {}.", p.name, b.label()), Err(t) => t } }
        }
    }
    let (mut open, mut new) = (true, false);
    crate::widgets::by_top(ctx, egui::Id::new("pie edit"), None);
    egui::Window::new("Pies").id(egui::Id::new("pie edit")).order(Order::Foreground).open(&mut open).collapsible(false).resizable(false)
        .default_pos(ctx.screen_rect().center() - vec2(496.0, 252.0)).show(ctx, |ui| {
        ui.set_width(SIDE + MIDDLE + RIGHT + 2.0 * GAP);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            let column = |ui: &mut Ui, w: f32, f: &mut dyn FnMut(&mut Ui)| {
                ui.allocate_ui_with_layout(vec2(w, TALL), egui::Layout::top_down(Align::Min), |ui| { ui.spacing_mut().item_spacing.x = 6.0; ui.set_min_size(vec2(w, TALL)); ui.set_max_size(vec2(w, TALL)); f(ui) });
            };
            column(ui, SIDE, &mut |ui| new = side(ui, st, &pies, &mut e));
            // The menu just clicked shows from the next frame.
            let pie = pie.as_ref().filter(|p| p.id == e.id);
            if let Some(pie) = pie {
                let mut v = items(st, pie);
                let was = v.clone();
                e.slot = e.slot.min(v.len().saturating_sub(1));
                column(ui, MIDDLE, &mut |ui| menu_side(ui, st, pie, &mut v, &mut e));
                column(ui, RIGHT, &mut |ui| {
                    widgets::choose(ui, &mut e.style, &[(false, "Commands", ""), (true, "Appearance", "")]);
                    ui.add_space(3.0);
                    if !e.style { return choices(ui, st, &mut v, &mut e) }
                    let was = style(st, &pie.id);
                    let mut s = was.clone();
                    appearance(ui, &mut s);
                    if s != was { set_style(st, pie, s) }
                });
                if v != was { set_items(st, pie, v) }
            }
        });
    });
    if new { make(st, &e.id) } else if open { st.pie.edit = Some(e) }
}
/// The pies. Returns whether a new one is wanted.
fn side(ui: &mut Ui, st: &mut Studio, pies: &[Pie], e: &mut Edit) -> bool {
    let mut new = false;
    let gone: Vec<Pie> = given(st).filter(|p| st.prefs.gone_pies.contains(&p.id)).cloned().collect();
    ui.spacing_mut().item_spacing.y = 2.0;
    egui::ScrollArea::vertical().id_salt("pie list").max_height(TALL).auto_shrink(false).show_list(ui, |ui| {
        for p in pies {
            let k = key(st, p).map_or(String::new(), |b| b.label());
            let on = p.id == e.id;
            let r = line(ui, None, &p.name, &k, on, theme::text());
            let r = if p.hint.is_empty() { r } else { r.on_hover_text(&p.hint) };
            if r.clicked() && !on { *e = Edit { group: e.group, style: e.style, ..Edit::on(&p.id) } }
        }
        new = line(ui, Some(&ic::ADD), "New pie", "", false, theme::dim()).clicked();
        for p in &gone { if line(ui, Some(&ic::LOOP_BACK), &p.name, "", false, theme::off()).on_hover_text("Deleted. Click to bring it back").clicked() { restore(st, p); *e = Edit { group: e.group, style: e.style, ..Edit::on(&p.id) } } }
    });
    new
}
/// One line of the list at the left.
fn line(ui: &mut Ui, icon: Option<&'static Icon>, name: &str, hint: &str, on: bool, ink: Color32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let p = ui.painter_at(r);
    if on || resp.hovered() { p.rect_filled(r, 9.0, if on { theme::accent() } else { theme::hover() }); }
    let ink = if on { theme::on_accent() } else if resp.hovered() { theme::text() } else { ink };
    if let Some(i) = icon { icons::paint(&p, pos2(r.min.x + 19.0, r.center().y), 17.0, i, ink) }
    let end = p.text(pos2(r.max.x - 10.0, r.center().y), egui::Align2::RIGHT_CENTER, hint, small(), if on { ink } else { theme::dim() });
    p.with_clip_rect(Rect::from_min_max(r.min, pos2(end.min.x - 4.0, r.max.y)).intersect(p.clip_rect())).text(pos2(r.min.x + if icon.is_some() { 35.0 } else { 12.0 }, r.center().y), egui::Align2::LEFT_CENTER, name, font(), ink);
    resp
}
/// Name, key and places of the menu. What is rarely needed is behind one button.
fn menu_side(ui: &mut Ui, st: &mut Studio, pie: &Pie, v: &mut Vec<String>, e: &mut Edit) {
    let own = st.prefs.own_pies.iter().any(|o| o.id == pie.id);
    let k = key(st, pie);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), egui::Layout::right_to_left(Align::Center), |ui| {
        icons::menu(ui, &ic::COLLAPSEMENU, "", |ui| {
            if !own {
                ui.add_enabled_ui(*v != pie.items, |ui| if icons::entry(ui, &ic::LOOP_BACK, "Default commands").clicked() { *v = pie.items.clone(); ui.close_menu() });
                ui.add_enabled_ui(k != pie.key, |ui| if icons::entry(ui, &ic::LOOP_BACK, "Default key").clicked() { if let Err(t) = set_key(st, pie, pie.key) { st.status = t } ui.close_menu() });
            }
            ui.add_enabled_ui(k.is_some(), |ui| if icons::entry(ui, &ic::X, "No key").clicked() { let _ = set_key(st, pie, None); ui.close_menu() });
            ui.add_enabled_ui(list(st).iter().any(|p| style(st, &p.id) != style(st, &pie.id)), |ui| if icons::entry(ui, &ic::COLOR, "Same look for all pies").clicked() {
                let look = style(st, &pie.id);
                for p in list(st) { set_style(st, &p, look.clone()) }
                ui.close_menu()
            });
            // A menu of an addon can be brought back; the user's own is gone for good.
            if icons::entry(ui, &ic::TRASH, if e.sure { "Click again to delete" } else { "Delete pie" }).clicked() {
                if !own || e.sure { delete(st, &pie.id); *v = items(st, pie); e.id.clear(); ui.close_menu() } else { e.sure = true }
            }
        });
        let t = if e.wait { "Press a key…".into() } else { k.map_or("Choose a key".into(), |b| format!("Key: {}", b.label())) };
        if ui.add(egui::Button::new(t).min_size(vec2(96.0, 26.0)).fill(if e.wait || k.is_none() { theme::accent() } else { theme::widget() })).on_hover_text("The key that opens this pie. Click, then press another one").clicked() { e.wait = !e.wait }
        // Looked up again: the menu above may just have deleted it.
        if let Some(o) = st.prefs.own_pies.iter_mut().find(|o| o.id == pie.id) {
            let r = ui.add(egui::TextEdit::singleline(&mut o.name).margin(vec2(8.0, 4.0)).char_limit(40).desired_width(f32::INFINITY));
            if std::mem::take(&mut e.name) { r.request_focus() }
        } else {
            ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(egui::RichText::new(&pie.name).size(14.5).strong().color(theme::strong())).truncate()));
        }
    });
    if let Some(n) = k.and_then(|b| taken(st, b)) { ui.colored_label(theme::tone(Color32::from_rgb(0xf0, 0x80, 0x70)), format!("This key now belongs to {n}.")); }
    let r = canvas(ui, ui.available_height());
    // The number of places, at the bottom of the wheel.
    let foot = Rect::from_min_max(pos2(r.min.x, r.max.y - 34.0), r.max);
    let wheel = Rect::from_min_max(r.min, pos2(r.max.x, foot.min.y));
    let look = style(st, &pie.id);
    if e.style { preview(ui, st, &look, v, wheel, e.slot) } else { slots(ui, st, &look, v, e, wheel) }
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(Rect::from_center_size(foot.center(), vec2(130.0, 26.0))).layout(egui::Layout::left_to_right(Align::Center)), |ui| {
        ui.add_enabled_ui(v.len() > 1, |ui| if icons::btn(ui, &ic::REMOVE, "Remove the chosen place").clicked() { v.remove(e.slot); e.slot = e.slot.min(v.len() - 1) });
        ui.add_sized([66.0, 26.0], egui::Label::new(egui::RichText::new(if v.len() == 1 { "1 place".into() } else { format!("{} places", v.len()) }).color(theme::dim())).selectable(false));
        ui.add_enabled_ui(v.len() < MAX, |ui| if icons::btn(ui, &ic::ADD, "Add a place").clicked() { v.push(String::new()); e.slot = v.len() - 1 });
    });
}
fn canvas(ui: &mut Ui, h: f32) -> Rect {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    ui.painter().rect_filled(r, 12.0, theme::canvas());
    r
}
/// The measures of the menu drawn whole in `r`.
fn fit(p: &Painter, s: &Style, l: &[Look], r: Rect) -> Dims {
    let need = Dims::new(s, 1.0).room(p, l);
    Dims::new(s, ((r.width() / 2.0 - 8.0) / need.x).min((r.height() / 2.0 - 8.0) / need.y).min(1.0))
}
/// The menu as it will open, to choose its appearance: what is under the pointer is shown as chosen.
fn preview(ui: &Ui, st: &Studio, s: &Style, v: &[String], r: Rect, slot: usize) {
    let defs = shortcuts::all();
    let l: Vec<Look> = v.iter().map(|x| look(st, &defs, x)).map(|k| Look { usable: true, on: false, ..k }).collect();
    let p = ui.painter_at(r);
    let d = fit(&p, s, &l, r);
    let at = d.places(&p, r.center(), &l);
    let over = ui.input(|i| i.pointer.latest_pos()).filter(|q| r.contains(*q)).and_then(|q| at.iter().position(|r| r.contains(q)).or_else(|| d.towards(q - r.center(), l.len())));
    d.paint(&p, r.center(), &l, &at, over.or(Some(slot)));
}
/// The places of the menu: a click chooses one, a drag swaps two of them, and a command of the list
/// can be dropped on one.
fn slots(ui: &mut Ui, st: &Studio, s: &Style, v: &mut Vec<String>, e: &mut Edit, r: Rect) {
    let resp = ui.interact(r, ui.id().with("pie places"), Sense::click_and_drag());
    crate::widgets::holds(ui, r);
    let p = ui.painter_at(r);
    let defs = shortcuts::all();
    let full: Vec<Look> = v.iter().map(|x| look(st, &defs, x)).collect();
    // Short names: the whole menu fits beside the list.
    let looks: Vec<Look> = full.iter().map(|k| Look { icon: k.icon, name: if k.name.chars().count() > 13 { k.name.chars().take(12).chain(['…']).collect() } else { k.name.clone() }, hint: String::new(), usable: true, on: false }).collect();
    let d = fit(&p, s, &looks, r);
    let at = d.places(&p, r.center(), &looks);
    let q = ui.input(|i| i.pointer.latest_pos()).filter(|q| r.contains(*q));
    let over = q.and_then(|q| at.iter().position(|r| r.contains(q)).or_else(|| d.towards(q - r.center(), v.len())));
    if resp.contains_pointer() {
        if ui.input(|i| i.pointer.primary_pressed()) { if let Some(i) = over { (e.slot, e.drag) = (i, Some(i)) } }
        if ui.input(|i| i.pointer.secondary_pressed()) { if let Some(i) = over { e.slot = i } }
    }
    d.paint(&p, r.center(), &looks, &at, Some(e.slot));
    let aim = |i: usize| { p.rect_stroke(at[i].expand(2.0), d.corner(at[i]) + 2.0, Stroke::new(2.0_f32, theme::select())); };
    if let Some(from) = e.drag {
        if let Some(i) = over.filter(|i| *i != from) { aim(i); ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing) }
        if !ui.input(|i| i.pointer.primary_down()) {
            if let Some(i) = over { v.swap(from, i); e.slot = i }
            e.drag = None;
        }
    } else if egui::DragAndDrop::has_payload_of_type::<Item>(ui.ctx()) {
        if let Some(i) = over {
            aim(i);
            if ui.input(|i| i.pointer.any_released()) { if let Some(x) = egui::DragAndDrop::take_payload::<Item>(ui.ctx()) { v[i] = x.0.clone(); e.slot = i } }
        }
    } else if let Some(i) = q.and_then(|q| at.iter().position(|r| r.contains(q))).filter(|i| d.names != Names::Always || looks[*i].name != full[*i].name) { resp.clone().on_hover_text_at_pointer(&full[i].name); }
    resp.context_menu(|ui| {
        ui.add_enabled_ui(!v[e.slot].is_empty(), |ui| if icons::entry(ui, &ic::X, "Empty this place").clicked() { v[e.slot].clear(); ui.close_menu() });
        ui.add_enabled_ui(v.len() > 1, |ui| if icons::entry(ui, &ic::REMOVE, "Remove this place").clicked() { v.remove(e.slot); e.slot = e.slot.min(v.len() - 1); ui.close_menu() });
    });
}
/// How a pie looks.
fn appearance(ui: &mut Ui, s: &mut Style) {
    egui::Frame::none().fill(theme::card()).rounding(12.0).inner_margin(egui::Margin::symmetric(14.0, 12.0)).stroke(Stroke::new(1.0_f32, theme::edge())).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 10.0;
        ui.label("Names");
        widgets::choose(ui, &mut s.names, &[(Names::Always, "Always", ""), (Names::Pointed, "Pointed at", "Icons, with the name of the one you point at"), (Names::Never, "Never", "")]);
        ui.add_enabled_ui(s.names != Names::Never, |ui| widgets::check(ui, &mut s.shortcuts, "Show shortcuts"));
        widgets::check(ui, &mut s.ring, "Show centre ring");
        ui.add_space(2.0);
        for (name, v, r) in [("Circle size (%)", &mut s.circle, CIRCLE), ("Button size (%)", &mut s.buttons, BUTTONS), ("Button roundness (%)", &mut s.corners, 0..=100)] { widgets::slider_int(ui, name, v, r); }
        ui.add_enabled_ui(*s != Style::default(), |ui| if icons::labeled(ui, &ic::LOOP_BACK, "Default").clicked() { *s = Style::default() });
    });
}
/// Every command that can go in a menu, sorted, for the place chosen. The one it has empties it.
fn choices(ui: &mut Ui, st: &Studio, v: &mut [String], e: &mut Edit) {
    let defs = shortcuts::all();
    let of = |g: &str| defs.iter().filter(|d| d.group == g && d.action != Action::DeleteBack).map(|d| d.id.clone()).collect::<Vec<_>>();
    // The tools as the toolbar sorts them, whatever the user made of theirs.
    let mut tools: Vec<(String, Vec<String>)> = crate::prefs::default_groups().into_iter().map(|g| (format!("Tools: {}", g.name), g.tools.iter().flat_map(|t| [Some(format!("Tool{:?}", t.0)), (t.0 == crate::tools::Tool::StylePicker).then(|| "ToolRgbPicker".into())]).flatten().filter(|t| defs.iter().any(|d| d.id == *t)).collect())).collect();
    let rest: Vec<String> = of("Tools").into_iter().filter(|x| !tools.iter().any(|g| g.1.contains(x))).collect();
    tools.push(("Tools: Brush size".into(), rest));
    let addons = st.addons.list.iter().filter(|a| !st.prefs.addons_off.contains(&a.id) && !a.commands.is_empty()).map(|a| (a.name.clone(), a.commands.iter().map(|c| format!("{}/{}", a.id, c.id)).collect())).collect();
    let one = |t: &str, g: &str| vec![(t.to_string(), of(g))];
    let kinds: [(&str, Vec<(String, Vec<String>)>); 7] = [
        ("Tools", tools), ("Brushes", vec![("Brushes".into(), st.brushes.iter().map(|b| format!("{BRUSH}{}", b.name)).collect())]), ("Layers", one("Layers and drawings", "Layers and drawings")),
        ("View", one("View", "View")), ("Playback", one("Playback", "Playback")), ("File", one("File and edit", "File and edit")), ("Addons", addons),
    ];
    if kinds.get(e.group).is_none_or(|k| k.1.is_empty()) { e.group = 0 }
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        let w = ui.available_width();
        ui.add(egui::TextEdit::singleline(&mut e.find).margin(vec2(8.0, 5.0)).hint_text("Search").desired_width(w - 126.0));
        // A search looks in all of them.
        egui::ComboBox::from_id_salt("pie kind").width(ui.available_width()).selected_text(if e.find.trim().is_empty() { kinds[e.group].0 } else { "All" }).show_ui(ui, |ui| {
            for (i, (n, l)) in kinds.iter().enumerate() { if !l.is_empty() && ui.selectable_label(e.find.trim().is_empty() && e.group == i, *n).clicked() { e.group = i; e.find.clear() } }
        });
    });
    let q = e.find.trim().to_lowercase();
    let mut pick = None;
    egui::Frame::none().fill(theme::sunk()).rounding(10.0).inner_margin(6.0).show(ui, |ui| {
        let h = ui.available_height().max(120.0);
        egui::ScrollArea::vertical().id_salt(("pie commands", e.group)).max_height(h).min_scrolled_height(h).auto_shrink(false).show_list(ui, |ui| {
            ui.set_max_width(ui.available_width() - 8.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            let mut none = true;
            for (g, l) in kinds.iter().enumerate().filter(|(i, _)| !q.is_empty() || *i == e.group).flat_map(|(_, k)| &k.1) {
                let l: Vec<(&String, Look)> = l.iter().map(|x| (x, look(st, &defs, x))).filter(|(_, k)| k.name.to_lowercase().contains(&q)).collect();
                if l.is_empty() { continue }
                if !none { ui.add_space(7.0) }
                none = false;
                // A category in one part has its name above already.
                if !q.is_empty() || kinds[e.group].1.len() > 1 { ui.horizontal(|ui| { ui.add_space(6.0); ui.label(egui::RichText::new(g.strip_prefix("Tools: ").unwrap_or(g)).size(11.0).color(theme::dim())); }); }
                for (x, k) in l { if command(ui, x, &k, v, e.slot) { pick = Some(x.clone()) } }
            }
            if none { ui.weak("Nothing by that name."); }
        });
    });
    if let Some(x) = pick { if v.get(e.slot) == Some(&x) { v[e.slot].clear() } else { put(v, e, &x) } }
}
/// One command of the list: icon, name, shortcut, and a dot when the menu has it already.
fn command(ui: &mut Ui, x: &str, k: &Look, v: &[String], slot: usize) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 27.0), Sense::click_and_drag());
    let (on, has) = (v.get(slot).is_some_and(|s| s == x), v.iter().any(|s| s == x));
    if ui.is_rect_visible(r) {
        let p = ui.painter_at(r);
        if on || resp.hovered() { p.rect_filled(r, 8.0, if on { theme::accent() } else { theme::hover() }); }
        let ink = if on { theme::on_accent() } else { theme::text() };
        icons::paint(&p, pos2(r.min.x + 16.0, r.center().y), 17.0, k.icon, ink);
        if has && !on { p.circle_filled(pos2(r.max.x - 11.0, r.center().y), 3.0, theme::accent_hot()); }
        let end = p.text(pos2(r.max.x - 22.0, r.center().y), egui::Align2::RIGHT_CENTER, &k.hint, small(), if on { ink } else { theme::dim() });
        p.with_clip_rect(Rect::from_min_max(r.min, pos2(end.min.x - 6.0, r.max.y)).intersect(p.clip_rect())).text(pos2(r.min.x + 32.0, r.center().y), egui::Align2::LEFT_CENTER, &k.name, font(), ink);
    }
    if resp.drag_started() { egui::DragAndDrop::set_payload(ui.ctx(), Item(x.into())) }
    if resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        if let Some(q) = ui.input(|i| i.pointer.latest_pos()) {
            let p = ui.ctx().layer_painter(egui::LayerId::new(Order::Tooltip, egui::Id::new("pie carried")));
            let g = p.layout_no_wrap(k.name.clone(), font(), theme::on_accent());
            let b = Rect::from_min_size(q + vec2(12.0, 6.0), g.size() + vec2(18.0, 10.0));
            p.rect_filled(b, 9.0, theme::accent());
            p.galley(b.min + vec2(9.0, 5.0), g, theme::on_accent());
        }
    }
    resp.clicked()
}

/// Another look, chosen in the window, for the pictures of the documentation.
#[cfg(test)]
pub fn sample_look(st: &mut Studio, window: bool, names: Names, circle: usize, buttons: usize, corners: usize) {
    if window { edit(st, None); if let Some(e) = &mut st.pie.edit { e.style = true } }
    if let Some(p) = list(st).first() { set_style(st, p, Style { names, circle, buttons, corners, ..Default::default() }) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::Tool;
    use egui::Modifiers;
    use std::path::Path;
    struct Bench { ctx: egui::Context, st: Studio, ws: Workspace, t: f64 }
    impl Bench {
        fn new() -> Bench {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            let mut st = Studio::new();
            st.addons.list = vec![crate::addons::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../addons/pie-menu")).unwrap()];
            assert!(st.addons.list[0].errors.is_empty(), "{:?}", st.addons.list[0].errors);
            Bench { ctx, st, ws: Workspace::new(), t: 0.0 }
        }
        fn go(&mut self, dt: f64, events: Vec<Event>) {
            self.t += dt;
            let i = egui::RawInput { time: Some(self.t), events, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))), ..Default::default() };
            let _ = self.ctx.run(i, |ctx| { window(ctx, &mut self.st); follow(ctx, &mut self.st, &mut self.ws); shortcuts::handle(ctx, &mut self.st, &mut self.ws, &mut Default::default()) });
        }
        fn key(&mut self, key: Key, pressed: bool, dt: f64) { self.go(dt, vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]) }
        fn at(&mut self, x: f32, y: f32) { self.go(0.02, vec![Event::PointerMoved(pos2(x, y))]) }
        fn click(&mut self, x: f32, y: f32, button: PointerButton) { for pressed in [true, false] { self.go(0.02, vec![Event::PointerMoved(pos2(x, y)), Event::PointerButton { pos: pos2(x, y), button, pressed, modifiers: Modifiers::NONE }]) } }
    }
    #[test]
    fn a_held_key_picks_by_direction_and_a_tap_leaves_the_menu_open() {
        let mut b = Bench::new();
        b.at(600.0, 400.0);
        b.key(Key::Q, true, 0.02);
        assert!(b.st.pie.open.is_some() && b.st.modal());
        b.at(600.0, 460.0);
        b.key(Key::Q, false, 0.4);
        assert!(b.st.pie.open.is_none());
        assert_eq!(b.st.tool, Tool::Animate, "the fifth of eight is straight down");
        // Held for long, then let go at the centre: nothing.
        b.at(600.0, 400.0);
        b.key(Key::Q, true, 0.02);
        b.key(Key::Q, false, 0.6);
        assert!(b.st.pie.open.is_none() && b.st.tool == Tool::Animate);
        // Tapped: it waits for a click.
        b.key(Key::Q, true, 0.02);
        b.key(Key::Q, false, 0.05);
        assert!(b.st.pie.open.is_some());
        b.click(600.0, 300.0, PointerButton::Primary);
        assert!(b.st.pie.open.is_none() && b.st.tool == Tool::Brush);
        // A right click or the key again closes it.
        for end in 0..2 {
            b.at(600.0, 400.0);
            b.key(Key::Q, true, 0.02);
            b.key(Key::Q, false, 0.05);
            if end == 0 { b.click(600.0, 460.0, PointerButton::Secondary) } else { b.at(600.0, 460.0); b.key(Key::Q, true, 0.02); b.key(Key::Q, false, 0.02) }
            assert!(b.st.pie.open.is_none() && b.st.tool == Tool::Brush);
        }
    }
    #[test]
    fn the_camera_and_the_light_table_answer_in_a_pie() {
        let mut b = Bench::new();
        let pie = list(&b.st).into_iter().find(|p| p.id == "pie-menu/view").unwrap();
        let mut v = items(&b.st, &pie);
        assert_eq!(v[7], "CameraView");
        v[4] = "LightTable".into();
        set_items(&mut b.st, &pie, v);
        // The last of eight is up and to the left, the fifth straight down. Clicked, then by direction.
        for held in [false, true] { for (x, y) in [(520.0, 320.0), (600.0, 512.0)] {
            let was = (b.st.view.outside, b.st.view.light);
            b.at(600.0, 400.0);
            b.key(Key::W, true, 0.02);
            if held { b.at(x, y); b.key(Key::W, false, 0.4) } else { b.key(Key::W, false, 0.05); b.click(x, y, PointerButton::Primary) }
            assert!(b.st.pie.open.is_none());
            let camera = y < 400.0;
            assert_eq!((b.st.view.outside, b.st.view.light), (was.0 != camera, was.1 == camera), "held: {held}, camera: {camera}");
        } }
        assert!(b.st.view.camera_view, "the view still follows the camera");
    }
    #[test]
    fn menus_are_changed_and_keep_only_what_differs() {
        let mut b = Bench::new();
        let pie = list(&b.st)[0].clone();
        let st = &mut b.st;
        let mut v = items(st, &pie);
        v[0] = "brush:HB Pencil".into();
        set_items(st, &pie, v.clone());
        assert_eq!(items(st, &pie), v);
        let brush = |s: &str| Binding::parse(s);
        assert!(set_key(st, &pie, brush("B")).unwrap_err().contains("Brush"), "a key of the app is not taken from it");
        assert!(set_key(st, &pie, brush("W")).unwrap_err().contains("pie"));
        set_key(st, &pie, brush("Alt + Q")).unwrap();
        assert_eq!(key(st, &pie), brush("Alt + Q"));
        let kept = serde_json::to_string(&st.prefs).unwrap();
        assert_eq!(serde_json::from_str::<crate::prefs::Prefs>(&kept).unwrap().pies, st.prefs.pies);
        set_key(st, &pie, pie.key).unwrap();
        set_items(st, &pie, pie.items.clone());
        assert!(st.prefs.pies.is_empty());
        // The key given to a command afterwards is that command's.
        let d = shortcuts::all().into_iter().find(|d| d.id == "Fit").unwrap();
        st.prefs.keys.set(&d, pie.key);
        b.key(Key::Q, true, 0.02);
        assert!(b.st.pie.open.is_none());
        b.key(Key::Q, false, 0.02);
        // Turned off with its addon.
        b.st.prefs.addons_off.push("pie-menu".into());
        b.key(Key::W, true, 0.02);
        assert!(b.st.pie.open.is_none());
    }
    #[test]
    fn a_menu_can_be_made_filled_and_deleted() {
        let mut b = Bench::new();
        let id = create(&mut b.st);
        assert_ne!(create(&mut b.st), id);
        let pie = list(&b.st).into_iter().find(|p| p.id == id).unwrap();
        assert!(key(&b.st, &pie).is_none() && items(&b.st, &pie).iter().all(|x| x.is_empty()));
        set_key(&mut b.st, &pie, Binding::parse("Alt + Q")).unwrap();
        b.st.brush_ui.window = None;
        // Chosen one after the other, commands fill the empty places in turn.
        let (mut v, mut e) = (items(&b.st, &pie), Edit::on(&id));
        for x in ["ToolBrush", "ToolFill"] { put(&mut v, &mut e, x) }
        assert_eq!((v[0].as_str(), v[1].as_str(), e.slot), ("ToolBrush", "ToolFill", 2));
        // A place that had a command is replaced and stays chosen.
        e.slot = 0;
        put(&mut v, &mut e, "ToolEraser");
        assert_eq!((v[0].as_str(), e.slot), ("ToolEraser", 0));
        set_items(&mut b.st, &pie, v);
        let kept: crate::prefs::Prefs = serde_json::from_str(&serde_json::to_string(&b.st.prefs).unwrap()).unwrap();
        assert_eq!((&kept.own_pies, &kept.pies), (&b.st.prefs.own_pies, &b.st.prefs.pies));
        // Even without any addon.
        b.st.addons.list.clear();
        b.at(600.0, 400.0);
        b.go(0.02, vec![Event::Key { key: Key::Q, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::ALT }]);
        assert!(b.st.pie.open.is_some());
        b.key(Key::Escape, true, 0.02);
        delete(&mut b.st, &id);
        assert!(b.st.prefs.own_pies.len() == 1 && b.st.prefs.pies.is_empty());
        edit(&mut b.st, None);
        for _ in 0..3 { b.go(0.02, vec![]) }
        assert!(b.st.pie.edit.is_some());
        b.st.prefs.own_pies.clear();
        for _ in 0..3 { b.go(0.02, vec![]) }
        assert!(b.st.pie.edit.is_some(), "with no menu at all, the window can still make one");
    }
    #[test]
    fn a_menu_of_an_addon_can_be_deleted_and_brought_back() {
        let mut b = Bench::new();
        let pie = list(&b.st)[0].clone();
        let mut v = items(&b.st, &pie);
        v[0] = "ToolTracker".into();
        set_items(&mut b.st, &pie, v.clone());
        for _ in 0..2 { delete(&mut b.st, &pie.id) }
        assert!(list(&b.st).len() == 2 && b.st.prefs.gone_pies.len() == 1);
        b.at(600.0, 400.0);
        b.key(Key::Q, true, 0.02);
        assert!(b.st.pie.open.is_none(), "its key opens nothing");
        b.key(Key::Q, false, 0.02);
        let kept: crate::prefs::Prefs = serde_json::from_str(&serde_json::to_string(&b.st.prefs).unwrap()).unwrap();
        assert_eq!(kept.gone_pies, b.st.prefs.gone_pies, "still deleted the next time");
        restore(&mut b.st, &pie);
        assert!(b.st.prefs.gone_pies.is_empty() && key(&b.st, &pie) == pie.key && items(&b.st, &pie) == v, "back as it was");
        // Its key was given to another menu meanwhile.
        delete(&mut b.st, &pie.id);
        let other = list(&b.st)[0].clone();
        set_key(&mut b.st, &other, pie.key).unwrap();
        restore(&mut b.st, &pie);
        assert!(key(&b.st, &pie).is_none() && key(&b.st, &other) == pie.key);
        // All of them deleted: the window still opens, to make one or bring them back.
        for p in list(&b.st) { delete(&mut b.st, &p.id) }
        edit(&mut b.st, None);
        for _ in 0..3 { b.go(0.02, vec![]) }
        assert!(list(&b.st).is_empty() && b.st.pie.edit.is_some());
    }
    #[test]
    fn the_users_own_pie_is_deleted_from_the_window() {
        // Deleting the last of them crashed the app: its name was still drawn in the same frame.
        for others in [0, 1] {
            let mut b = Bench::new();
            let ids: Vec<String> = (0..=others).map(|_| create(&mut b.st)).collect();
            let id = ids.last().unwrap();
            edit(&mut b.st, Some(id));
            for _ in 0..4 { b.go(0.02, vec![]) }
            let o = pos2(600.0 - 496.0, 400.0 - 252.0);
            // The button at the right of the name, then down its menu to the last line.
            let more = o + vec2(652.0, 56.0);
            b.at(more.x, more.y);
            b.click(more.x, more.y, PointerButton::Primary);
            let y = (0..40).map(|k| more.y + 16.0 + 6.0 * k as f32).find(|y| {
                b.at(more.x + 10.0, *y);
                b.click(more.x + 10.0, *y, PointerButton::Primary);
                b.st.pie.edit.as_ref().unwrap().sure
            }).expect("the menu has Delete pie");
            assert_eq!(b.st.prefs.own_pies.len(), others + 1, "it asks first");
            b.click(more.x + 10.0, y, PointerButton::Primary);
            for _ in 0..3 { b.go(0.02, vec![]) }
            assert!(b.st.prefs.own_pies.len() == others && b.st.prefs.own_pies.iter().all(|p| p.id != *id && p.name == "My pie"));
            assert!(b.st.pie.edit.as_ref().is_some_and(|e| e.id != *id), "another pie is shown");
        }
    }
    #[test]
    fn the_window_takes_clicks_and_drags() {
        let mut b = Bench::new();
        edit(&mut b.st, None);
        for _ in 0..4 { b.go(0.02, vec![]) }
        // From the corner of the window: the list, a place, New pie, Appearance.
        let o = pos2(600.0 - 496.0, 400.0 - 252.0);
        let (hook, tracker, third, new, look) = (o + vec2(745.0, 254.0), o + vec2(745.0, 282.0), o + vec2(608.0, 279.0), o + vec2(80.0, 178.0), o + vec2(820.0, 73.0));
        let first = list(&b.st)[0].clone();
        b.click(tracker.x, tracker.y, PointerButton::Primary);
        assert_eq!(items(&b.st, &first)[0], "ToolTracker", "a click fills the place chosen");
        b.click(tracker.x, tracker.y, PointerButton::Primary);
        assert_eq!(items(&b.st, &first)[0], "", "again, it empties it");
        let press = |q: Pos2, pressed| Event::PointerButton { pos: q, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        b.at(hook.x, hook.y);
        b.go(0.02, vec![press(hook, true)]);
        for k in 1..=5 { let q = hook + (third - hook) * (k as f32 / 5.0); b.at(q.x, q.y) }
        b.go(0.02, vec![press(third, false)]);
        b.go(0.02, vec![]);
        assert_eq!(items(&b.st, &first)[2], "ToolHook", "dragged from the list onto a place");
        b.at(look.x, look.y);
        b.click(look.x, look.y, PointerButton::Primary);
        assert!(b.st.pie.edit.as_ref().unwrap().style);
        b.at(third.x, third.y);
        b.click(third.x, third.y, PointerButton::Primary);
        assert_eq!(items(&b.st, &first)[2], "ToolHook", "the preview changes nothing");
        b.at(new.x, new.y);
        b.click(new.x, new.y, PointerButton::Primary);
        for _ in 0..3 { b.go(0.02, vec![]) }
        assert_eq!(b.st.prefs.own_pies.len(), 1);
        assert_eq!(b.st.pie.edit.as_ref().unwrap().id, b.st.prefs.own_pies[0].id, "the new menu is the one shown");
    }
    #[test]
    fn the_menu_fits_on_the_screen_and_directions_go_around() {
        let mut b = Bench::new();
        b.at(3.0, 3.0);
        b.key(Key::Q, true, 0.02);
        let o = b.st.pie.open.as_ref().unwrap();
        assert!(o.center.x > REACH + 40.0 && o.center.y > REACH, "{:?}", o.center);
        let d = Dims::new(&Style::default(), 1.0);
        for n in 1..=MAX { for i in 0..n { assert_eq!(d.towards(way(i, n) * 60.0, n), Some(i)) } }
        assert!(Pie::new("a", "b", "", "", "", &["Nothing".into()]).is_err() && Pie::new("a", "b", "", "", "Q Q", &["Play".into()]).is_err());
        // No command covers another, for any number of them.
        let p = b.ctx.layer_painter(egui::LayerId::background());
        for n in 1..=MAX {
            let l: Vec<Look> = (0..n).map(|_| Look { icon: &ic::ADD, name: "A rather long command name".into(), hint: "Ctrl + Shift + S".into(), on: false, usable: true }).collect();
            for names in [Names::Always, Names::Pointed, Names::Never] { for circle in [50, 75, 100, 200] { for buttons in [75, 100, 175] {
                let d = Dims::new(&Style { names, circle, buttons, ..Default::default() }, 1.0);
                let at = d.places(&p, Pos2::ZERO, &l);
                for i in 0..n {
                    for j in 0..i { assert!(!at[i].intersects(at[j]), "{n}: {i} and {j}, {names:?} {circle} {buttons}") }
                    assert!(!at[i].intersects(Rect::from_center_size(Pos2::ZERO, egui::Vec2::splat(2.0 * RING))), "{n}: {i} on the centre, {names:?} {circle} {buttons}");
                    // Its own direction leads to it.
                    let near = vec2(way(i, n).x * d.reach, at[i].center().y);
                    assert_eq!(d.towards(near, n), Some(i), "{n}: {i}, {names:?} {circle} {buttons}");
                }
            } } }
        }
    }
    #[test]
    fn the_default_look_is_the_one_from_before() {
        let mut b = Bench::new();
        b.go(0.02, vec![]);
        let p = b.ctx.layer_painter(egui::LayerId::background());
        for n in 1..=MAX {
            let l: Vec<Look> = (0..n).map(|_| Look { icon: &ic::ADD, name: "Brush".into(), hint: "B".into(), on: false, usable: true }).collect();
            for (i, r) in Dims::new(&Style::default(), 1.0).places(&p, Pos2::ZERO, &l).iter().enumerate() {
                let y = way(i, n).y * 112.0;
                assert!((r.center().y - y).abs() < 0.01 && r.height() == 32.0 && Dims::new(&Style::default(), 1.0).corner(*r) == 12.0, "{n}: {i}");
            }
        }
    }
    #[test]
    fn the_appearance_is_kept_and_changes_the_menu() {
        assert_eq!(serde_json::from_str::<crate::prefs::Prefs>("{}").unwrap().pie_style, Style::default(), "preferences from before");
        let mut b = Bench::new();
        // The general look from before is that of every pie, until one gets its own.
        b.st.prefs.pie_style = Style { corners: 20, ..Default::default() };
        let l = list(&b.st);
        assert!(l.iter().all(|p| style(&b.st, &p.id).corners == 20));
        let own = Style { names: Names::Pointed, shortcuts: false, circle: 60, buttons: 150, corners: 20, ring: false };
        set_style(&mut b.st, &l[0], own.clone());
        assert!(style(&b.st, &l[0].id) == own && style(&b.st, &l[1].id) == b.st.prefs.pie_style, "the others keep theirs");
        set_style(&mut b.st, &l[1], Style::default());
        assert_eq!(style(&b.st, &l[1].id), Style::default());
        // A new one looks like the one it is made from.
        make(&mut b.st, &l[0].id);
        assert_eq!(style(&b.st, &b.st.prefs.own_pies[0].id), own);
        b.st.pie.edit = None;
        let kept: crate::prefs::Prefs = serde_json::from_str(&serde_json::to_string(&b.st.prefs).unwrap()).unwrap();
        assert_eq!((&kept.pie_style, &kept.pies), (&b.st.prefs.pie_style, &b.st.prefs.pies));
        // Opened in a corner, the name of any command stays on the screen.
        b.at(3.0, 3.0);
        b.key(Key::Q, true, 0.02);
        let c = b.st.pie.open.as_ref().unwrap().center;
        let defs = shortcuts::all();
        let l: Vec<Look> = b.st.pie.open.as_ref().unwrap().items.iter().map(|x| look(&b.st, &defs, x)).collect();
        let (d, p) = (Dims::new(&b.st.pie.open.as_ref().unwrap().style, 1.0), b.ctx.layer_painter(egui::LayerId::background()));
        for (i, r) in d.places(&p, c, &l).iter().enumerate() { let t = d.tag(&p, *r, i, &l); assert!(t.min.x >= 0.0 && t.min.y >= 0.0, "{i}: {t:?}") }
        // Chosen by direction as before.
        b.at(3.0, 63.0);
        b.key(Key::Q, false, 0.4);
        assert_eq!(b.st.tool, Tool::Animate);
        // The window shows it, on both pages.
        edit(&mut b.st, None);
        for style in [true, false] { b.st.pie.edit.as_mut().unwrap().style = style; for _ in 0..3 { b.go(0.02, vec![]) } assert!(b.st.pie.edit.is_some()) }
    }
}

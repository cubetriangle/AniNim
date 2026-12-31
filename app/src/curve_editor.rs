//! Interactive keyframe curve editor for stage objects and FX nodes.
use crate::app::Studio;
use crate::widgets::List;
use crate::curve::*;
use crate::icon_data as ic;
use crate::icons;
use crate::popup;
use crate::theme;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key as K, Modifiers, PointerButton, Pos2, Rect, Sense, Stroke, Ui};
use std::collections::{BTreeSet, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Owner { Object(u32), Node(u32) }
pub type Chan = (Owner, usize);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode { Move, Rotate, Scale }
#[derive(Clone)]
struct Xform {
    mode: Mode,
    origin: Pos2,
    /// Channels before the edit: every update starts again from these, so cancel is exact.
    before: Vec<(Chan, Channel)>,
    /// G / S: ends on click. Otherwise ends on release.
    modal: bool,
    axis: Option<bool>,
    /// A number typed replaces the pointer.
    typed: crate::typed::Typed,
}

enum Drag { Pan, /** With the keys whose handles were shown as it began. */ Box(Pos2, HashSet<(Chan, u32)>), Scrub,
    /// Ctrl + middle drag: frames and values zoom apart about the start, given as (frame, value).
    Zoom { at: Pos2, f: f32, v: f32 } }

pub struct CurveEd {
    /// Frames and values at the centre, pixels per unit.
    pub(crate) center: (f32, f32),
    pub(crate) scale: (f32, f32),
    pub sel: HashSet<(Chan, u32)>,
    /// Handles selected without their key (true: the left one). Their key is in `sel` all the same:
    /// it is the one being set, but only these move.
    tips: HashSet<(Chan, u32, bool)>,
    pub active: Option<Chan>,
    /// Curves selected with the active one. Those of the selected keys count too: see `chosen`.
    pub picked: HashSet<Chan>,
    /// The timeline's selected keys as last seen here, and the curves they brought.
    from_sheet: (BTreeSet<(u32, i32)>, HashSet<Chan>),
    /// The modifier containers.
    pub mods: crate::modifier_panel::Mods,
    normalize: bool,
    snap: bool,
    all_objects: bool,
    show_handles: bool,
    /// Several keys turn and scale each about itself: only their handles change.
    each: bool,
    clip: Vec<(Chan, Key)>,
    xform: Option<Xform>,
    drag: Option<Drag>,
    home: bool,
    /// On its way there: how far, and the centre and scale it left.
    way: Option<(f32, Pt2, Pt2)>,
    search: String,
}
impl Default for CurveEd {
    fn default() -> Self {
        Self {
            center: (12.0, 0.0), scale: (14.0, 1.0), sel: HashSet::new(), tips: HashSet::new(), active: None, picked: HashSet::new(), from_sheet: Default::default(), mods: Default::default(), normalize: false, snap: true,
            all_objects: false, show_handles: true, each: false, clip: vec![], xform: None, drag: None, home: true, way: None, search: String::new(),
        }
    }
}
type Pt2 = (f32, f32);
impl CurveEd {
    /// Frame the curves, the view gliding there.
    fn frame(&mut self) { (self.home, self.way) = (true, Some((0.0, self.center, self.scale))) }
    pub fn modal(&self) -> bool { self.xform.as_ref().is_some_and(|x| x.modal) }
    /// Curves came or went: what was selected may be another one now.
    pub fn forget(&mut self) { self.sel.clear(); self.picked.clear(); self.active = None }
    /// Select these curves' keys and frame them.
    pub fn focus(&mut self, list: &[(Chan, Vec<u32>)]) {
        self.sel = list.iter().flat_map(|(c, k)| k.iter().map(move |k| (*c, *k))).collect();
        self.picked.clear();
        self.active = list.first().map(|c| c.0);
        self.home = true;
    }
    pub fn busy(&self) -> bool { self.xform.is_some() || self.drag.is_some() }
}

pub fn channel(st: &Studio, c: Chan) -> Option<&Channel> {
    match c.0 {
        Owner::Object(o) => st.project.object(o)?.channels.get(c.1),
        Owner::Node(n) => st.project.graph.node(n)?.params.get(c.1),
    }
}
pub fn channel_mut(st: &mut Studio, c: Chan) -> Option<&mut Channel> {
    match c.0 {
        Owner::Object(o) => st.project.object_mut(o)?.channels.get_mut(c.1),
        Owner::Node(n) => st.project.graph.node_mut(n)?.params.get_mut(c.1),
    }
}

/// Groups shown in the list: active object, its effect nodes, and the node selected in the graph.
fn groups(st: &Studio) -> Vec<(Owner, String, usize)> {
    let mut v = vec![];
    let objs: Vec<u32> = if st.curves.all_objects { st.project.objects.iter().map(|o| o.id).collect() } else { vec![st.obj] };
    let mut nodes = vec![];
    for id in objs {
        if let Some(o) = st.project.object(id) {
            v.push((Owner::Object(id), o.name.clone(), o.channels.len()));
            if let Some(c) = st.project.graph.chain(id) { nodes.extend(c.fx); nodes.extend(c.blend) }
        }
    }
    nodes.extend(st.nodes.sel.iter().copied().filter(|n| !nodes.contains(n)).collect::<Vec<_>>());
    for n in nodes {
        if let Some(n) = st.project.graph.node(n).filter(|n| !n.params.is_empty()) {
            v.push((Owner::Node(n.id), format!("fx: {}", n.kind.spec().name), n.params.len()));
        }
    }
    v
}

/// Every channel of the list, in its order.
fn listed(st: &Studio) -> Vec<Chan> { groups(st).into_iter().flat_map(|(o, _, n)| (0..n).map(move |i| (o, i))).collect() }
/// Channels drawn in the graph.
fn shown(st: &Studio) -> Vec<Chan> {
    let on = chosen(st);
    listed(st).into_iter().filter(|c| channel(st, *c).is_some_and(|ch| ch.visible && (ch.animated() || on.contains(c)))).collect()
}
/// The active curve, while it is in the list: another layer's is out of sight, and left alone.
pub fn active(st: &Studio) -> Option<Chan> { st.curves.active.filter(|c| listed(st).contains(c)) }
/// The selected curves, in the order of the list: those picked by their name or their line, those
/// of the selected keys, and the active one.
pub fn chosen(st: &Studio) -> Vec<Chan> {
    let e = &st.curves;
    listed(st).into_iter().filter(|c| e.active == Some(*c) || e.picked.contains(c) || e.sel.iter().any(|s| s.0 == *c)).collect()
}
/// A click on a curve: alone, one more or less (Ctrl), or every one from the active one to it
/// (Shift), among `order`. Selected keys of the curves let go are let go too.
fn pick(st: &mut Studio, c: Chan, ctrl: bool, shift: bool, order: &[Chan]) {
    let mut v: HashSet<Chan> = chosen(st).into_iter().collect();
    let at = |c: Chan| order.iter().position(|o| *o == c);
    let from = active(st).and_then(at);
    match (from, at(c)) {
        (Some(a), Some(b)) if shift => v = order[a.min(b)..=a.max(b)].iter().copied().collect(),
        _ if ctrl && v.len() > 1 && v.remove(&c) => {
            if st.curves.active == Some(c) { st.curves.active = listed(st).into_iter().find(|c| v.contains(c)) }
        }
        _ => { if !ctrl { v.clear() } v.insert(c); st.curves.active = Some(c) }
    }
    for c in &v { if let Some(ch) = channel_mut(st, *c) { ch.visible = true } }
    st.curves.sel.retain(|s| v.contains(&s.0));
    st.curves.picked = v;
}
/// Selected keys bring their curve with them: one of theirs is the active one.
fn follow(st: &mut Studio) {
    let v: HashSet<Chan> = st.curves.sel.iter().map(|s| s.0).collect();
    if v.is_empty() || st.curves.active.is_some_and(|a| v.contains(&a) || st.curves.picked.contains(&a)) { return }
    st.curves.active = listed(st).into_iter().find(|c| v.contains(c));
}
/// Keys selected in the timeline bring their curves too. Curves picked here are kept, unless it is
/// a key itself that was clicked there and none of them has one.
fn follow_sheet(st: &mut Studio) {
    if st.curves.from_sheet.0 == st.sheet.keys { return }
    st.curves.from_sheet.0 = st.sheet.keys.clone();
    let with: Vec<Chan> = listed(st).into_iter().filter(|c| !in_sheet(st, *c).is_empty()).collect();
    if with.is_empty() || !st.curves.sel.is_empty() { return }
    let on: HashSet<Chan> = chosen(st).into_iter().collect();
    let own = !on.is_empty() && on != st.curves.from_sheet.1;
    if own && (st.sheet.sel.is_some() || with.iter().any(|c| on.contains(c))) { return }
    st.curves.active = with.first().copied();
    st.curves.picked = with.into_iter().collect();
    st.curves.from_sheet.1 = st.curves.picked.clone();
}
/// The keys of a curve that are selected in the timeline.
fn in_sheet(st: &Studio, c: Chan) -> Vec<u32> {
    let Owner::Object(o) = c.0 else { return vec![] };
    channel(st, c).map_or(vec![], |ch| ch.keys.iter().filter(|k| st.sheet.keys.contains(&(o, k.frame.round() as i32))).map(|k| k.id).collect())
}
/// The keys being set: those selected in the graph, or else in the timeline, on the selected curves.
fn marked(st: &Studio) -> HashSet<(Chan, u32)> {
    if !st.curves.sel.is_empty() || st.sheet.keys.is_empty() { return st.curves.sel.clone() }
    chosen(st).into_iter().flat_map(|c| in_sheet(st, c).into_iter().map(move |k| (c, k))).collect()
}

pub fn header(ui: &mut Ui, st: &mut Studio) {
    icons::menu(ui, &ic::KEYFRAME, "Key", |ui| key_menu(ui, st));
    let snap = st.curves.snap;
    icons::toggle(ui, &mut st.curves.snap, if snap { &ic::SNAP_ON } else { &ic::SNAP_OFF }, "Snap keys to whole frames (Ctrl inverts)");
    if icons::btn(ui, &ic::ZOOM_ALL, "Frame all  (Home)").clicked() { st.curves.frame() }
    icons::menu(ui, &ic::HIDE_OFF, "View", |ui| {
        let e = &mut st.curves;
        for (v, t) in [(&mut e.all_objects, "All objects"), (&mut e.show_handles, "Handles"), (&mut e.normalize, "Normalize"), (&mut e.each, "Rotate and scale each key on its own")] { crate::widgets::check(ui, v, t); }
    });
}
fn handle_icon(h: Handle) -> &'static icons::Icon {
    match h { Handle::Aligned => &ic::HANDLE_ALIGNED, Handle::Free => &ic::HANDLE_FREE, Handle::Vector => &ic::HANDLE_VECTOR, Handle::AutoClamped => &ic::HANDLE_AUTOCLAMPED }
}
fn interp_icon(i: Interp) -> &'static icons::Icon {
    match i {
        Interp::Constant => &ic::IPO_CONSTANT, Interp::Linear => &ic::IPO_LINEAR, Interp::Bezier => &ic::IPO_BEZIER, Interp::Sine => &ic::IPO_SINE,
        Interp::Cubic => &ic::IPO_CUBIC, Interp::Expo => &ic::IPO_EXPO, Interp::Back => &ic::IPO_BACK, Interp::Bounce => &ic::IPO_BOUNCE, Interp::Elastic => &ic::IPO_ELASTIC,
    }
}
fn easing_icon(e: Easing) -> &'static icons::Icon {
    match e { Easing::In => &ic::IPO_EASE_IN, Easing::Out => &ic::IPO_EASE_OUT, Easing::InOut => &ic::IPO_EASE_IN_OUT }
}

pub fn ui(ui: &mut Ui, st: &mut Studio) {
    let full = ui.available_rect_before_wrap();
    let left = Rect::from_min_size(full.min, vec2(230.0f32.min(full.width() * 0.36), full.height()));
    let graph = Rect::from_min_max(pos2(left.max.x + 10.0, full.min.y), full.max);
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(left), |ui| list(ui, st));
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(graph), |ui| plot(ui, st));
}

fn list(ui: &mut Ui, st: &mut Studio) {
    ui.add(egui::TextEdit::singleline(&mut st.curves.search).margin(egui::vec2(8.0, 4.0)).hint_text("Search").desired_width(f32::INFINITY));
    let q = st.curves.search.to_lowercase();
    let gs = groups(st);
    let (on, order) = (chosen(st), listed(st).into_iter().filter(|c| q.is_empty() || channel(st, *c).is_some_and(|c| c.name.to_lowercase().contains(&q))).collect::<Vec<_>>());
    egui::ScrollArea::vertical().id_salt("chlist").auto_shrink(false).show_list(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(3.0, 2.0);
        for (o, name, n) in gs {
            egui::CollapsingHeader::new(name).id_salt(o).default_open(true).show(ui, |ui| {
                for i in 0..n {
                    let id = (o, i);
                    if !order.contains(&id) { continue }
                    if line(ui, st, id, st.curves.active == Some(id), on.contains(&id)) {
                        let m = ui.input(|i| i.modifiers);
                        pick(st, id, m.command, m.shift, &order);
                    }
                }
            });
        }
    });
}
/// One curve of the list: its colour and its name, then what it has or can be switched. True when
/// it is clicked.
fn line(ui: &mut Ui, st: &mut Studio, id: Chan, active: bool, on: bool) -> bool {
    let Some(c) = channel_mut(st, id) else { return false };
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, &c.name));
    let over = ui.rect_contains_pointer(r);
    let fill = if active { theme::accent() } else if on { theme::mix(theme::panel(), theme::accent(), 0.45) } else if over { theme::hover() } else { Color32::TRANSPARENT };
    ui.painter().rect_filled(r, 7.0, fill);
    ui.painter().rect_filled(Rect::from_center_size(r.left_center() + vec2(10.0, 0.0), vec2(8.0, 14.0)), 4.0, theme::tone(theme::rgb(c.color)));
    // From the right: the eye and the lock, under the pointer or when they are not as usual.
    let mut x = r.max.x - 13.0;
    for (n, (v, yes, no, usual, tip)) in [(&mut c.visible, &ic::HIDE_OFF, &ic::HIDE_ON, true, "Show / hide"), (&mut c.locked, &ic::LOCKED, &ic::UNLOCKED, false, "Lock")].into_iter().enumerate() {
        let b = ui.interact(Rect::from_center_size(pos2(x, r.center().y), vec2(21.0, 22.0)), resp.id.with(n), Sense::click()).on_hover_text(tip);
        if b.clicked() { *v = !*v }
        if over || *v != usual { icons::paint(ui.painter(), pos2(x, r.center().y), 16.0, if *v { yes } else { no }, if b.hovered() { theme::strong() } else { theme::soft() }) }
        x -= 22.0;
    }
    if !c.modifiers.is_empty() { icons::paint(ui.painter(), pos2(x, r.center().y), 15.0, &ic::MODIFIER, theme::soft()); x -= 20.0 }
    let ink = if active { theme::on_accent() } else if on { theme::strong() } else if c.animated() { theme::text() } else { theme::dim() };
    let name = Rect::from_min_max(pos2(r.min.x + 21.0, r.min.y), pos2(x + 8.0, r.max.y));
    ui.painter().with_clip_rect(name.intersect(ui.clip_rect())).text(name.left_center(), Align2::LEFT_CENTER, &c.name, FontId::proportional(12.5), ink);
    resp.clicked()
}

/// The Curve panel: the curve, its selected keys, then its modifiers. Always the same rows, greyed
/// while they have nothing to act on.
pub fn side(ui: &mut Ui, st: &mut Studio) {
    follow_sheet(st);
    let act = active(st);
    ui.add_enabled_ui(act.is_some(), |ui| {
        let frame = egui::Frame::none().fill(theme::card()).rounding(12.0).inner_margin(egui::Margin::symmetric(10.0, 7.0)).stroke(Stroke::new(1.0_f32, theme::edge()));
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            curve_row(ui, st, act);
            keys_rows(ui, st);
        });
    });
    crate::modifier_panel::ui(ui, st);
}
fn curve_row(ui: &mut Ui, st: &mut Studio, act: Option<Chan>) {
    let (f, n) = (st.frame as f32, chosen(st).len());
    let menu = ui.id().with("curve-menu");
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 26.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let more = icons::btn(ui, &ic::COLLAPSEMENU, "Extrapolation, step, handles");
        if more.clicked() { popup::open(ui.ctx(), menu, more.rect.left_bottom()) }
        let Some(c) = act.and_then(|a| channel_mut(st, a)) else {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.label("No curve selected"));
            return;
        };
        ui.add_enabled_ui(!c.locked, |ui| {
            let here = c.key_at(f).is_some();
            if icons::btn(ui, if here { &ic::KEY_DEHLT } else { &ic::KEY_HLT }, if here { "Remove the keyframe at this frame" } else { "Insert a keyframe at this frame  (I)" }).clicked() {
                if here { c.unkey(f) } else { c.key_here(f) }
            }
        });
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            crate::color_picker::button(ui, "curve", &mut c.color);
            let name = if n > 1 { format!("{}  + {}", c.name, n - 1) } else { c.name.clone() };
            ui.add(egui::Label::new(egui::RichText::new(name).size(13.0).color(theme::strong())).truncate());
        });
    });
    popup::show(ui.ctx(), menu, |ui| {
        extrapolation(ui, st);
        step(ui, st);
        ui.separator();
        for (left, t) in [(true, "Left handle"), (false, "Right handle")] {
            popup::flyout(ui, &ic::HANDLE_ALIGNED, t, |ui| for h in Handle::ALL {
                if icons::labeled(ui, handle_icon(h), &format!("{h:?}")).clicked() { each(st, |k| if left { k.lt = h } else { k.rt = h }); popup::close(ui) }
            });
        }
    });
}
/// Lowest and highest of some values.
fn ends(v: impl Iterator<Item = f32>) -> Option<(f32, f32)> { v.fold(None, |e, v| Some(e.map_or((v, v), |(a, b): (f32, f32)| (a.min(v), b.max(v))))) }
/// A number, or the two ends of several: dragging then moves them all.
fn number(ui: &mut Ui, w: f32, name: &str, v: &mut f32, high: f32, speed: f64) -> egui::Response {
    let low = *v;
    let mut d = egui::DragValue::new(v).speed(speed).max_decimals(3);
    if !name.is_empty() { d = d.prefix(format!("{name}  ")) }
    let short = |v: f64, by: f64| (v * by).round() / by;
    d = if high - low > 1e-3 { d.custom_formatter(move |_, _| format!("{} … {}", short(low as f64, 100.0), short(high as f64, 100.0))) } else { d.custom_formatter(move |v, _| short(v, 1000.0).to_string()) };
    ui.add_sized([w, 24.0], d)
}
/// The frame, then the value of every selected curve: those of its selected keys, or else what it
/// is worth at the playhead.
fn values(ui: &mut Ui, st: &mut Studio) {
    let list = chosen(st);
    if list.is_empty() {
        ui.add_enabled_ui(false, |ui| ui.horizontal(|ui| {
            let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
            for name in ["Frame", "Value"] { ui.add_sized([w, 24.0], egui::DragValue::new(&mut 0.0).prefix(format!("{name}  ")).custom_formatter(|_, _| "–".into())); }
        }));
        return;
    }
    if let [c] = list[..] {
        ui.horizontal(|ui| {
            let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
            frame_field(ui, st, w);
            value_field(ui, st, c, w, "Value");
        });
        return;
    }
    let w = ui.available_width();
    frame_field(ui, st, w);
    for c in list {
        let Some((name, color)) = channel(st, c).map(|c| (c.name.clone(), c.color)) else { continue };
        ui.push_id(c, |ui| crate::widgets::row(ui, &name, None, |ui| {
            value_field(ui, st, c, 120.0, "");
            let (r, _) = ui.allocate_exact_size(vec2(8.0, 14.0), Sense::hover());
            ui.painter().rect_filled(r, 4.0, theme::tone(theme::rgb(color)));
        }));
    }
}
/// The frame of the selected keys, or the playhead's.
fn frame_field(ui: &mut Ui, st: &mut Studio, w: f32) {
    let on = marked(st);
    let keys = keys_of(st, &on);
    let Some((low, high)) = ends(keys.iter().map(|k| k.1.frame)) else {
        let mut f = st.frame as f32 + 1.0;
        let r = ui.add_sized([w, 24.0], egui::DragValue::new(&mut f).speed(0.1).max_decimals(0).range(1.0..=1e6).prefix("Frame  "));
        if r.changed() { st.stop(); st.frame = (f - 1.0).round().max(0.0) as usize }
        return;
    };
    let free = keys.iter().any(|(c, _)| channel(st, *c).is_some_and(|c| !c.locked));
    let mut f = low + 1.0;
    let r = ui.add_enabled_ui(free, |ui| number(ui, w, "Frame", &mut f, high + 1.0, 0.1)).inner;
    if r.changed() {
        // Keys selected in the timeline are known by their frame: moved, they are held here.
        if st.curves.sel.is_empty() { st.curves.sel = on.clone(); st.sheet.keys.clear() }
        let d = f - 1.0 - low;
        each(st, |k| k.frame += d);
    }
    if r.drag_stopped() || r.lost_focus() { for c in on.iter().map(|k| k.0).collect::<HashSet<_>>() { settle(st, c) } }
}
/// The value of one curve, with the menu of its keyframe.
fn value_field(ui: &mut Ui, st: &mut Studio, c: Chan, w: f32, name: &str) {
    let ids: Vec<u32> = marked(st).into_iter().filter(|k| k.0 == c).map(|k| k.1).collect();
    let (here, auto) = (st.frame as f32, st.prefs.auto_key);
    let Some(ch) = channel_mut(st, c) else { return };
    let keys = ends(ch.keys.iter().filter(|k| ids.contains(&k.id)).map(|k| k.value));
    let (low, high) = keys.unwrap_or_else(|| { let v = ch.base(here); (v, v) });
    let at = ch.keys.iter().find(|k| ids.contains(&k.id)).map_or(here, |k| k.frame);
    let mut v = low;
    // A colour goes from 0 to 1, a position over thousands.
    let speed = ((ch.max - ch.min) as f64 / 400.0).clamp(0.002, 0.5);
    let r = ui.scope(|ui| {
        if keys.is_none() && ch.animated() { ui.visuals_mut().override_text_color = Some(crate::timeline::ink(ch)) }
        ui.add_enabled_ui(!ch.locked, |ui| number(ui, w, name, &mut v, high, speed)).inner
    }).inner;
    if r.changed() && !ch.locked {
        if keys.is_none() { ch.put(here, v, auto) } else {
            // Typed, the number is for all the keys; dragged, each one moves as much.
            let (d, all) = (v - low, !r.dragged());
            let (min, max) = (ch.min, ch.max);
            for k in ch.keys.iter_mut().filter(|k| ids.contains(&k.id)) { k.value = if all { v } else { k.value + d }.clamp(min, max) }
            ch.refresh();
        }
    }
    r.context_menu(|ui| if crate::timeline::key_items(ui, ch, at) { ui.close_menu() });
}
fn keys_rows(ui: &mut Ui, st: &mut Studio) {
    values(ui, st);
    let keys: Vec<Key> = keys_of(st, &marked(st)).into_iter().filter(|(c, _)| channel(st, *c).is_some_and(|c| !c.locked)).map(|k| k.1).collect();
    // What the keys share, if they share it.
    fn same<T: PartialEq + Copy>(keys: &[Key], f: impl Fn(&Key) -> T) -> Option<T> { keys.first().map(&f).filter(|v| keys.iter().all(|k| f(k) == *v)) }
    use crate::widgets::row;
    ui.add_enabled_ui(!keys.is_empty(), |ui| {
        let now = same(&keys, |k| k.interp);
        row(ui, "Interpolation", None, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            // The other ones behind the last button, which shows the one in use.
            let plain = [Interp::Bezier, Interp::Linear, Interp::Constant];
            let other = now.filter(|i| !plain.contains(i));
            let r = icons::state(ui, other.map_or(&ic::DOWNARROW_HLT, interp_icon), other.is_some(), "More");
            let id = ui.id().with("interp");
            if r.clicked() { popup::open(ui.ctx(), id, r.rect.left_bottom()) }
            popup::show(ui.ctx(), id, |ui| for i in Interp::ALL.into_iter().filter(|i| !plain.contains(i)) {
                if icons::labeled(ui, interp_icon(i), &format!("{i:?}")).clicked() { each(st, |k| k.interp = i); popup::close(ui) }
            });
            for i in plain { if icons::state(ui, interp_icon(i), now == Some(i), &format!("{i:?}  (T)")).clicked() { each(st, |k| k.interp = i) } }
        });
        if now.is_some_and(|i| !matches!(i, Interp::Constant | Interp::Linear | Interp::Bezier)) {
            let now = same(&keys, |k| k.easing);
            row(ui, "Easing", None, |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for e in [Easing::InOut, Easing::Out, Easing::In] { if icons::state(ui, easing_icon(e), now == Some(e), &format!("{e:?}")).clicked() { each(st, |k| k.easing = e) } }
            });
        }
        let now = same(&keys, |k| (k.lt, k.rt));
        row(ui, "Handles", None, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for h in Handle::ALL.into_iter().rev() { if icons::state(ui, handle_icon(h), now == Some((h, h)), &format!("{h:?}  (V)")).clicked() { each(st, |k| { k.lt = h; k.rt = h }) } }
        });
    });
}

/// Value → display mapping (normalised channels span -1..1).
fn norm(st: &Studio, c: Chan) -> (f32, f32) {
    if !st.curves.normalize { return (0.0, 1.0) }
    // During a transform keep the mapping of the untouched curve, or the view would chase the pointer.
    let held = st.curves.xform.as_ref().and_then(|x| x.before.iter().find(|b| b.0 == c)).map(|b| &b.1);
    let Some(ch) = held.or_else(|| channel(st, c)) else { return (0.0, 1.0) };
    let (a, b) = ch.keys.iter().fold((f32::MAX, f32::MIN), |(a, b), k| (a.min(k.value), b.max(k.value)));
    if b - a < 1e-5 { return (if ch.keys.is_empty() { ch.default } else { a }, 1.0) }
    ((a + b) / 2.0, 2.0 / (b - a))
}

#[derive(Clone, Copy)]
struct Map { r: Rect, c: (f32, f32), s: (f32, f32) }
impl Map {
    fn x(&self, f: f32) -> f32 { self.r.center().x + (f - self.c.0) * self.s.0 }
    fn y(&self, v: f32) -> f32 { self.r.center().y - (v - self.c.1) * self.s.1 }
    fn f(&self, x: f32) -> f32 { (x - self.r.center().x) / self.s.0 + self.c.0 }
    fn v(&self, y: f32) -> f32 { (self.r.center().y - y) / self.s.1 + self.c.1 }
    fn p(&self, n: (f32, f32), f: f32, v: f32) -> Pos2 { pos2(self.x(f), self.y((v - n.0) * n.1)) }
}

fn tick(span: f32, px: f32) -> f32 {
    let raw = span / (px / 60.0).max(1.0);
    if !raw.is_finite() || raw <= 0.0 { return 1.0 }
    let m = 10f32.powf(raw.max(1e-9).log10().floor());
    *[1.0, 2.0, 5.0, 10.0].iter().find(|k| *k * m >= raw).unwrap_or(&10.0) * m
}

fn plot(ui: &mut Ui, st: &mut Studio) {
    let (rect, resp) = ui.allocate_exact_size(ui.available_size().max(vec2(20.0, 20.0)), Sense::click_and_drag());
    let chans = shown(st);
    let e = &mut st.curves;
    e.tips.retain(|t| e.sel.contains(&(t.0, t.1)));
    if st.curves.home { home(st, &chans, rect); st.curves.home = false }
    // A view that went infinite, NaN, flat or reversed (a zero-sized panel while pages switch,
    // keys far out) is framed again rather than drawn.
    let ok = |v: f32| v.is_finite();
    let (c, sc) = (st.curves.center, st.curves.scale);
    if !(ok(c.0) && ok(c.1) && ok(sc.0) && ok(sc.1) && sc.0 > 0.0 && sc.1 > 0.0) {
        home(st, &chans, rect);
        let (c, sc) = (st.curves.center, st.curves.scale);
        if !(ok(c.0) && ok(c.1) && ok(sc.0) && ok(sc.1) && sc.0 > 0.0 && sc.1 > 0.0) { st.curves.center = (0.0, 0.0); st.curves.scale = (8.0, 1.0) }
    }
    let mut m = Map { r: rect, c: st.curves.center, s: st.curves.scale };
    if let Some((t, c, s)) = &mut st.curves.way {
        *t += ui.input(|i| i.stable_dt).min(0.05) / 0.24;
        if *t >= 1.0 || !(s.0 > 0.0 && s.1 > 0.0) { st.curves.way = None } else {
            let k = *t * *t * (3.0 - 2.0 * *t);
            m.s = (s.0 * (m.s.0 / s.0).powf(k), s.1 * (m.s.1 / s.1).powf(k));
            m.c = (c.0 + (m.c.0 - c.0) * k, c.1 + (m.c.1 - c.1) * k);
            ui.ctx().request_repaint();
        }
    }
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 12.0, theme::sunk());
    // grid
    let fs = tick(rect.width() / m.s.0, rect.width()).max(1.0);
    // Grid lines by index, a bounded number of them: adding a small step to a large value can
    // stop changing it, and a loop waiting to pass the edge would then never end.
    let f0 = (m.f(rect.min.x) / fs).floor();
    for i in 0..400 {
        let f = (f0 + i as f32) * fs;
        if !(m.x(f) < rect.max.x) { break }
        p.vline(m.x(f), rect.y_range(), Stroke::new(1.0_f32, theme::veil(10)));
    }
    let vs = tick(rect.height() / m.s.1, rect.height());
    let v0 = (m.v(rect.max.y) / vs).floor();
    for i in 0..400 {
        let v = (v0 + i as f32) * vs;
        if !(m.y(v) > rect.min.y) { break }
        let a = if v.abs() < vs * 0.01 { 40 } else { 10 };
        p.hline(rect.x_range(), m.y(v), Stroke::new(1.0_f32, theme::veil(a)));
        p.text(pos2(rect.min.x + 4.0, m.y(v)), Align2::LEFT_CENTER, format!("{}", (v * 1000.0).round() / 1000.0), FontId::proportional(11.5), theme::dim());
    }
    let (ra, rb) = st.project.play_range();
    for (a, b, left) in [(rect.min.x, m.x(ra as f32), true), (m.x(rb as f32), rect.max.x, false)] {
        let (a, b) = (a.max(rect.min.x), b.min(rect.max.x));
        // Outer corners follow the rounded plot.
        let round = |e: bool| if e { 12.0 } else { 0.0 };
        let k = egui::Rounding { nw: round(left && a <= rect.min.x), sw: round(left && a <= rect.min.x), ne: round(!left && b >= rect.max.x), se: round(!left && b >= rect.max.x) };
        if b > a { p.rect_filled(Rect::from_min_max(pos2(a, rect.min.y), pos2(b, rect.max.y)), k, Color32::from_black_alpha(if theme::light() { 22 } else { 50 })); }
    }
    // The frames each modifier of the active channel acts on, as bars along the bottom.
    if let Some(ch) = active(st).and_then(|c| channel(st, c)) {
        for (i, (k, r)) in ch.modifiers.iter().filter(|k| k.enabled).filter_map(|k| Some((k, k.range?))).enumerate() {
            let (a, b) = (m.x(r.start).max(rect.min.x), m.x(r.end).min(rect.max.x));
            if b < a { continue }
            let y = rect.max.y - 14.0 - 18.0 * i as f32;
            let bar = Rect::from_min_max(pos2(a, y - 8.0), pos2(b.max(a + 2.0), y + 8.0));
            let col = theme::tone(theme::rgb(ch.color));
            p.rect_filled(bar, 4.0, col.gamma_multiply(0.3));
            p.with_clip_rect(bar.intersect(rect)).text(pos2(a + 6.0, y), Align2::LEFT_CENTER, k.kind.name(), FontId::proportional(11.5), theme::text());
        }
    }
    // curves
    let on = chosen(st);
    let armed = handled(st);
    // Lines and keys already drawn: where a curve of the same object runs over one of them, both
    // colours alternate, and its key is a ring around the other.
    let (mut drawn, mut dots): (Vec<(Owner, Vec<Pos2>)>, Vec<(Owner, Pos2)>) = (vec![], vec![]);
    for c in &chans {
        let Some(ch) = channel(st, *c) else { continue };
        // A value only tried here is a dot beside the curve, not a spike in it.
        let (held, mut ch) = (ch.held, ch.clone());
        ch.held = None;
        let n = norm(st, *c);
        let active = st.curves.active == Some(*c);
        let col = theme::tone(theme::rgb(ch.color)).gamma_multiply(if ch.locked { 0.35 } else if on.contains(c) { 1.0 } else { 0.7 });
        let steps = ((rect.width() / 3.0) as usize).min(4000);
        let pts = |f: &dyn Fn(f32) -> f32| -> Vec<Pos2> {
            (0..=steps).map(|i| { let t = m.f(rect.min.x + i as f32 * 3.0); m.p(n, t, f(t)) }).collect()
        };
        if !ch.modifiers.is_empty() {
            // keyed curve underneath, modified result on top
            p.extend(egui::Shape::dashed_line(&pts(&|t| ch.base(t)), Stroke::new(1.0_f32, col.gamma_multiply(0.5)), 4.0, 4.0));
        }
        let line = pts(&|t| ch.eval(t));
        let stroke = Stroke::new(if active { 2.2 } else if on.contains(c) { 1.8 } else { 1.3_f32 }, col);
        let under: Vec<&Vec<Pos2>> = drawn.iter().filter(|d| d.0 == c.0).map(|d| &d.1).collect();
        for part in seen_parts(&line, &under) { p.add(egui::Shape::line(part.to_vec(), stroke)); }
        drawn.push((c.0, line));
        if let Some((f, v)) = held { p.circle_stroke(m.p(n, f, v), 4.0, Stroke::new(1.6_f32, theme::held())); }
        for (i, k) in ch.keys.iter().enumerate() {
            let q = m.p(n, k.frame, k.value);
            let on = st.curves.sel.contains(&(*c, k.id));
            let sel = whole(st, *c, k.id);
            if armed.contains(&(*c, k.id)) {
                for (h, t, left) in arms(&ch, i, on) {
                    let lit = sel || st.curves.tips.contains(&(*c, k.id, left));
                    let hp = m.p(n, k.frame + h.0, k.value + h.1);
                    let hc = theme::tone(match t { Handle::Free => Color32::GRAY, Handle::Aligned => Color32::from_rgb(220, 130, 190), Handle::Vector => Color32::from_rgb(110, 190, 90), Handle::AutoClamped => Color32::from_rgb(220, 190, 80) });
                    let hc = if on { hc } else { hc.gamma_multiply(0.45) };
                    p.line_segment([q, hp], Stroke::new(if lit { 1.6_f32 } else { 1.0 }, hc));
                    p.circle(hp, if lit { 4.5 } else { 4.0 }, if lit { theme::select() } else { theme::canvas() }, Stroke::new(1.3_f32, hc));
                }
            }
            if dots.iter().any(|d| d.0 == c.0 && d.1.distance(q) < 1.0) {
                p.circle_stroke(q, 7.5, Stroke::new(if sel { 2.4_f32 } else { 1.6 }, if sel { theme::select() } else { col }));
                continue;
            }
            dots.push((c.0, q));
            p.circle(q, if sel { 5.0 } else { 4.0 }, if sel { theme::select() } else if theme::light() { theme::sunk() } else { Color32::from_gray(20) }, Stroke::new(1.2_f32, col));
        }
    }
    // ruler + playhead
    let ruler = Rect::from_min_size(rect.min, vec2(rect.width(), 28.0));
    p.rect_filled(ruler, egui::Rounding { nw: 12.0, ne: 12.0, sw: 0.0, se: 0.0 }, theme::card());
    for i in 0..400 {
        let f = (f0 + i as f32) * fs;
        if !(m.x(f) < rect.max.x) { break }
        p.text(pos2(m.x(f), ruler.center().y), Align2::CENTER_CENTER, format!("{}", f as i64 + 1), FontId::proportional(11.5), theme::text());
    }
    let x = m.x(st.frame as f32);
    p.vline(x, rect.y_range(), Stroke::new(1.5_f32, theme::accent()));
    let tag = Rect::from_center_size(pos2(x, ruler.center().y), vec2(34.0, 20.0));
    p.rect_filled(tag, 8.0, theme::accent());
    p.text(tag.center(), Align2::CENTER_CENTER, st.frame + 1, FontId::proportional(12.0), theme::on_accent());
    if chans.is_empty() {
        p.text(rect.center() - vec2(0.0, 22.0), Align2::CENTER_CENTER, "Pick a curve on the left, then Ctrl+click here or press I", FontId::proportional(12.0), theme::dim());
    }
    if let Some(Drag::Box(a, _)) = &st.curves.drag {
        if let Some(b) = resp.interact_pointer_pos() {
            // A faint tint and a crisp edge: keys, handles and curves stay visible through it.
            let c = theme::accent();
            p.rect(Rect::from_two_pos(*a, b), 4.0, theme::wash(32), Stroke::new(1.0_f32, c));
        }
    }
    interact(ui, st, &resp, m, ruler, &chans);
    // Right-click menu, with its submenus as flyouts to the side.
    let menu = ui.id().with("key-menu");
    if resp.secondary_clicked() { if let Some(p) = resp.interact_pointer_pos() { popup::open(ui.ctx(), menu, p) } }
    popup::show(ui.ctx(), menu, |ui| key_menu(ui, st));
}

/// The parts of a line to draw: all of it, but dashes where it runs over one already drawn.
fn seen_parts<'a>(line: &'a [Pos2], under: &[&Vec<Pos2>]) -> Vec<&'a [Pos2]> {
    let hidden = |i: usize| i / 4 % 2 == 1 && under.iter().any(|u| u.get(i).is_some_and(|q| q.distance(line[i]) < 1.0));
    let (mut v, mut from) = (vec![], None);
    for i in 0..line.len() {
        if hidden(i) { if let Some(a) = from.take() { v.push(&line[a..=i]) } } else if from.is_none() { from = Some(i.saturating_sub(1)) }
    }
    if let Some(a) = from { v.push(&line[a..]) }
    v
}

fn home(st: &mut Studio, chans: &[Chan], r: Rect) {
    let only = !st.curves.sel.is_empty();
    let (mut a, mut b) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
    for c in chans {
        let n = norm(st, *c);
        let Some(ch) = channel(st, *c) else { continue };
        for k in ch.keys.iter().filter(|k| !only || st.curves.sel.contains(&(*c, k.id))) {
            let v = (k.value - n.0) * n.1;
            a = (a.0.min(k.frame), a.1.min(v));
            b = (b.0.max(k.frame), b.1.max(v));
        }
    }
    if a.0 > b.0 { a = (0.0, -100.0); b = (st.project.len().max(24) as f32, 100.0) }
    let (w, h) = ((b.0 - a.0).max(8.0), (b.1 - a.1).max(if st.curves.normalize { 1.0 } else { 10.0 }));
    st.curves.center = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    st.curves.scale = (r.width() * 0.85 / w, (r.height() - 30.0).max(20.0) * 0.8 / h);
}

/// The active curve first: where two curves share a point, Scale X and Scale Y for instance, the
/// pointer takes that one.
fn active_first(st: &Studio, chans: &[Chan]) -> Vec<Chan> {
    let mut v = chans.to_vec();
    v.sort_by_key(|c| st.curves.active != Some(*c));
    v
}

/// Nearest key under the pointer.
fn hit_key(st: &Studio, m: Map, chans: &[Chan], q: Pos2) -> Option<(Chan, u32)> {
    let mut best = (10.0, None);
    for c in &active_first(st, chans) {
        let n = norm(st, *c);
        let Some(ch) = channel(st, *c).filter(|c| !c.locked) else { continue };
        for k in &ch.keys {
            let d = m.p(n, k.frame, k.value).distance(q);
            if d < best.0 { best = (d, Some((*c, k.id))) }
        }
    }
    best.1
}
/// A key selected as a whole, not by one of its handles only.
fn whole(st: &Studio, c: Chan, id: u32) -> bool { let e = &st.curves; e.sel.contains(&(c, id)) && ![true, false].iter().any(|l| e.tips.contains(&(c, id, *l))) }
/// The keys whose handles are shown: the selected ones, and all those of the selected curves.
fn handled(st: &Studio) -> HashSet<(Chan, u32)> {
    if !st.curves.show_handles { return HashSet::new() }
    chosen(st).into_iter().filter_map(|c| Some((c, channel(st, c).filter(|c| !c.locked && c.visible)?))).flat_map(|(c, ch)| ch.keys.iter().map(move |k| (c, k.id))).collect()
}
/// The handles of a key that are shown: offset, kind, and whether it is the left one. Both when it
/// is selected, otherwise those that shape the curve.
fn arms(ch: &Channel, i: usize, on: bool) -> impl Iterator<Item = ((f32, f32), Handle, bool)> {
    let k = &ch.keys[i];
    let bezier = |i: usize| ch.keys[i].interp == Interp::Bezier;
    let (l, r) = (on || i > 0 && bezier(i - 1), on || i + 1 < ch.keys.len() && bezier(i));
    [l.then_some((k.l, k.lt, true)), r.then_some((k.r, k.rt, false))].into_iter().flatten()
}
/// The handle under the pointer, unless a key is nearer.
fn hit_handle(st: &Studio, m: Map, q: Pos2) -> Option<(Chan, u32, bool)> {
    let (mut best, mut key) = ((7.0, None), f32::MAX);
    for (c, id) in handled(st) {
        let (n, Some(ch)) = (norm(st, c), channel(st, c)) else { continue };
        let Some(i) = ch.keys.iter().position(|k| k.id == id) else { continue };
        let k = &ch.keys[i];
        key = key.min(m.p(n, k.frame, k.value).distance(q));
        let on = st.curves.sel.contains(&(c, id));
        for (h, _, left) in arms(ch, i, on) {
            // Of two in one place, that of the selected key.
            let d = m.p(n, k.frame + h.0, k.value + h.1).distance(q) - if on { 0.5 } else { 0.0 };
            if d < best.0 { best = (d, Some((c, id, left))) }
        }
    }
    best.1.filter(|_| best.0 < key)
}
fn hit_curve(st: &Studio, m: Map, chans: &[Chan], q: Pos2) -> Option<Chan> {
    active_first(st, chans).into_iter().find(|c| {
        let n = norm(st, *c);
        channel(st, *c).is_some_and(|ch| (-4..=4).any(|d| {
            let t = m.f(q.x + d as f32);
            m.p(n, t, ch.eval(t)).distance(q) < 5.0
        }))
    })
}

fn begin_xform(st: &mut Studio, mode: Mode, origin: Pos2, modal: bool) {
    let set: HashSet<Chan> = st.curves.sel.iter().map(|s| s.0).collect();
    let before = set.into_iter().filter_map(|c| Some((c, channel(st, c).filter(|c| !c.locked)?.clone()))).collect();
    st.curves.xform = Some(Xform { mode, origin, before, modal, axis: None, typed: Default::default() });
}

/// The middle of the keys being transformed, on screen.
fn middle(st: &Studio, x: &Xform, m: Map) -> Pos2 {
    let (mut sum, mut n) = (egui::Vec2::ZERO, 0.0);
    for (c, old) in &x.before {
        let to = norm(st, *c);
        for k in old.keys.iter().filter(|k| st.curves.sel.contains(&(*c, k.id))) { sum += m.p(to, k.frame, k.value).to_vec2(); n += 1.0 }
    }
    if n > 0.0 { (sum / n).to_pos2() } else { x.origin }
}
fn turned(v: egui::Vec2, a: f32) -> egui::Vec2 { let (s, c) = a.sin_cos(); vec2(v.x * c - v.y * s, v.x * s + v.y * c) }

fn update_xform(st: &mut Studio, m: Map, q: Pos2, snap: bool) {
    let Some(x) = st.curves.xform.clone() else { return };
    let mid = middle(st, &x, m);
    let typed = x.typed.on().then(|| x.typed.value());
    // How far the pointer went, or the number typed: along the frames, unless Y says otherwise.
    let (dx, dy) = match typed { Some(v) => { let v = v.unwrap_or(0.0); if x.axis == Some(false) { (0.0, v) } else { (v, 0.0) } } None => (m.f(q.x) - m.f(x.origin.x), m.v(q.y) - m.v(x.origin.y)) };
    let (dx, dy) = (if x.axis == Some(false) { 0.0 } else { dx }, if x.axis == Some(true) { 0.0 } else { dy });
    let by = match typed { Some(v) => v.unwrap_or(1.0), None => {
        // Away from the middle, larger; begun close to it, no faster than from 60 points.
        let from = x.origin.distance(mid);
        (1.0 + (q.distance(mid) - from) / from.max(60.0)).max(0.0)
    } };
    let (kx, ky) = (if x.axis == Some(false) { 1.0 } else { by }, if x.axis == Some(true) { 1.0 } else { by });
    // Clockwise on screen; a number typed turns the other way, as in Blender.
    let angle = match typed { Some(v) => -v.unwrap_or(0.0).to_radians(), None => {
        let (a, b) = (x.origin - mid, q - mid);
        if a.length() < 1.0 || b.length() < 1.0 { 0.0 } else { (a.x * b.y - a.y * b.x).atan2(a.x * b.x + a.y * b.y) }
    } };
    let full: Vec<(Chan, f32)> = x.before.iter().flat_map(|(c, ch)| ch.keys.iter().filter(|k| whole(st, *c, k.id)).map(|k| (*c, k.frame)).collect::<Vec<_>>()).collect();
    let pivot = full.iter().map(|k| k.1).sum::<f32>() / full.len().max(1) as f32;
    // On one frame, a key has nothing to turn or grow about but itself: its handles do.
    let own = st.curves.each || full.iter().all(|k| (k.1 - pivot).abs() < 0.01);
    for (c, old) in &x.before {
        let n = norm(st, *c);
        let mut ch = old.clone();
        let vp = {
            let v: Vec<f32> = old.keys.iter().filter(|k| whole(st, *c, k.id)).map(|k| k.value).collect();
            v.iter().sum::<f32>() / v.len().max(1) as f32
        };
        // A handle turned as it is seen.
        let px = vec2(m.s.0, -m.s.1 * n.1);
        let turn = |h: (f32, f32)| { let v = turned(vec2(h.0, h.1) * px, angle) / px; (v.x, v.y) };
        for k in ch.keys.iter_mut().filter(|k| whole(st, *c, k.id)) {
            match x.mode {
                Mode::Move => { k.frame += dx; k.value += dy / n.1 }
                Mode::Scale => {
                    if !own { k.frame = pivot + (k.frame - pivot) * kx; k.value = vp + (k.value - vp) * ky }
                    k.l = (k.l.0 * kx.abs(), k.l.1 * ky);
                    k.r = (k.r.0 * kx.abs(), k.r.1 * ky);
                }
                Mode::Rotate => {
                    if !own { let p = mid + turned(m.p(n, k.frame, k.value) - mid, angle); (k.frame, k.value) = (m.f(p.x), m.v(p.y) / n.1 + n.0) }
                    (k.l, k.r) = (turn(k.l), turn(k.r));
                }
            }
            if x.mode == Mode::Rotate || x.mode == Mode::Scale && own {
                // Set by hand from now on, or they would be worked out again. Each stays on its side.
                (k.l.0, k.r.0) = (k.l.0.min(-0.01), k.r.0.max(0.01));
                for t in [&mut k.lt, &mut k.rt] { *t = match *t { Handle::AutoClamped => Handle::Aligned, Handle::Vector => Handle::Free, t => t } }
            }
            if snap && (x.mode == Mode::Move || !own) { k.frame = k.frame.round() }
            k.value = k.value.clamp(ch.min, ch.max);
        }
        ch.refresh();
        // The handles selected alone, about their key.
        for (_, id, left) in st.curves.tips.iter().filter(|t| t.0 == *c) {
            let Some(k) = old.keys.iter().find(|k| k.id == *id) else { continue };
            let h = if *left { k.l } else { k.r };
            let to = match x.mode { Mode::Move => (h.0 + dx, h.1 + dy / n.1), Mode::Scale => (h.0 * kx, h.1 * ky), Mode::Rotate => turn(h) };
            ch.move_handle(*id, *left, to);
        }
        if let Some(dst) = channel_mut(st, *c) { *dst = ch }
    }
}

/// Moved keys win over unmoved ones that share their frame.
fn end_xform(st: &mut Studio) {
    let Some(x) = st.curves.xform.take() else { return };
    for (c, _) in x.before { settle(st, c) }
}
/// One key at most on a frame of this curve, a selected one first.
fn settle(st: &mut Studio, c: Chan) {
    let keep: HashSet<u32> = st.curves.sel.iter().filter(|s| s.0 == c).map(|s| s.1).collect();
    if let Some(ch) = channel_mut(st, c).filter(|c| !c.locked) {
        let moved: Vec<f32> = ch.keys.iter().filter(|k| keep.contains(&k.id)).map(|k| k.frame).collect();
        ch.keys.retain(|k| keep.contains(&k.id) || !moved.iter().any(|f| (f - k.frame).abs() < 0.01));
        let mut seen: Vec<f32> = vec![];
        ch.keys.retain(|k| { let dup = seen.iter().any(|f| (f - k.frame).abs() < 0.01); seen.push(k.frame); !dup });
        ch.refresh();
    }
}

fn interact(ui: &mut Ui, st: &mut Studio, resp: &egui::Response, m: Map, ruler: Rect, chans: &[Chan]) {
    let (mods, pointer, primary, middle) = ui.input(|i| (
        i.modifiers, i.pointer.latest_pos().unwrap_or(m.r.center()), i.pointer.button_pressed(PointerButton::Primary),
        i.pointer.button_pressed(PointerButton::Middle),
    ));
    let snap = st.curves.snap != mods.command;
    if resp.hovered() {
        let (s, z) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
        let [sx, sy] = st.prefs.graph_zoom;
        let k = |speed: f32| (s.y * 0.004 * speed).exp() * z.powf(speed);
        let (kx, ky) = if mods.shift { ((s.x * 0.004 * sx).exp(), 1.0) } else if mods.alt { (1.0, k(sy)) } else { (k(sx), k(sy)) };
        // The fingers carry what is between them; the wheel and the trackpad zoom about the pointer.
        let nav = st.view.nav.take();
        if nav.is_some_and(|n| n.fit) { st.curves.frame(); ui.ctx().request_repaint() }
        let (kx, ky) = nav.map_or(if st.view.fingers { (1.0, 1.0) } else { (kx, ky) }, |n| if mods.shift { (n.zoom, 1.0) } else if mods.alt { (1.0, n.zoom) } else { (n.zoom, n.zoom) });
        let (pointer, shift) = nav.map_or((pointer, egui::Vec2::ZERO), |n| (n.middle, n.shift));
        let (f, v) = (m.f(pointer.x), m.v(pointer.y));
        let pointer = pointer + shift;
        let c = &mut st.curves;
        // On its way, the view is left alone, or taken from where it is seen.
        let moves = (kx, ky) != (1.0, 1.0) || shift != egui::Vec2::ZERO;
        if moves && c.way.take().is_some() { (c.center, c.scale) = (m.c, m.s) }
        if c.way.is_none() {
        c.scale = ((c.scale.0 * kx).clamp(0.05, 400.0), (c.scale.1 * ky).clamp(1e-4, 1e5));
        c.center = (f - (pointer.x - m.r.center().x) / c.scale.0, v + (pointer.y - m.r.center().y) / c.scale.1);
        }
    }
    // G, R or S: X and Y keep to the frames or the values, a number replaces the pointer.
    if let Some(mut x) = st.curves.xform.take_if(|x| x.modal) {
        ui.input_mut(|i| i.events.retain(|e| {
            let egui::Event::Key { key, physical_key, pressed: true, repeat, modifiers: m, .. } = e else { return true };
            if m.command || m.ctrl || m.alt { return true }
            match key {
                K::X | K::Y => if !repeat && x.mode != Mode::Rotate { let a = *key == K::X; x.axis = if x.axis == Some(a) { None } else { Some(a) } },
                _ if *repeat && *key != K::Backspace => return true,
                _ => return !x.typed.press(*key, *physical_key),
            }
            false
        }));
        let p = ui.painter_at(m.r);
        if x.mode != Mode::Move && !x.typed.on() { p.extend(egui::Shape::dashed_line(&[self::middle(st, &x, m), pointer], Stroke::new(1.0_f32, theme::soft()), 4.0, 4.0)); }
        if x.typed.on() || x.axis.is_some() {
            let name = match x.mode { Mode::Move => "Move", Mode::Rotate => "Rotate", Mode::Scale => "Scale" };
            let axis = match x.axis { Some(true) => " X", Some(false) => " Y", None => "" };
            let g = p.layout_no_wrap(format!("{name}{axis}  {}{}", x.typed.shown(), if x.mode == Mode::Rotate { "°" } else { "" }).trim_end().into(), FontId::proportional(13.0), theme::strong());
            let r = Rect::from_min_size(pointer + vec2(16.0, 14.0), g.size() + vec2(14.0, 8.0));
            p.rect_filled(r, 7.0, theme::card());
            p.galley(r.min + vec2(7.0, 4.0), g, theme::strong());
        }
        st.curves.xform = Some(x);
        update_xform(st, m, pointer, snap);
        let (ok, cancel) = ui.input(|i| (
            primary || i.key_pressed(K::Enter), i.key_pressed(K::Escape) || i.pointer.button_pressed(PointerButton::Secondary),
        ));
        if cancel { cancel_xform(st) } else if ok { end_xform(st) }
        ui.ctx().request_repaint();
        return;
    }
    if resp.hovered() && middle {
        st.curves.drag = Some(if mods.command { Drag::Zoom { at: pointer, f: m.f(pointer.x), v: m.v(pointer.y) } } else { Drag::Pan });
    }
    if resp.is_pointer_button_down_on() && primary {
        if ruler.contains(pointer) { st.curves.drag = Some(Drag::Scrub) }
        else if let Some(t) = hit_handle(st, m, pointer) {
            let (key, was) = ((t.0, t.1), whole(st, t.0, t.1));
            let e = &mut st.curves;
            if !mods.shift {
                if !e.tips.contains(&t) { e.picked.clear(); (e.sel, e.tips) = ([key].into(), [t].into()) }
            } else if e.tips.remove(&t) {
                if !e.tips.contains(&(t.0, t.1, !t.2)) { e.sel.remove(&key); }
            } else if was {
                // Out of a key selected whole: its other handle stays.
                e.tips.insert((t.0, t.1, !t.2));
            } else { e.sel.insert(key); e.tips.insert(t); }
            e.active = Some(t.0);
            if e.tips.contains(&t) { begin_xform(st, Mode::Move, pointer, false) }
        }
        else if let Some(hit) = hit_key(st, m, chans, pointer) {
            let part = !whole(st, hit.0, hit.1);
            st.curves.tips.retain(|t| (t.0, t.1) != hit);
            let sel = &mut st.curves.sel;
            // By a handle only until now: whole.
            if part { sel.remove(&hit); }
            if mods.shift { if !sel.remove(&hit) { sel.insert(hit); } }
            else if !sel.contains(&hit) { sel.clear(); sel.insert(hit); st.curves.picked.clear() }
            st.curves.active = Some(hit.0);
            if st.curves.sel.contains(&hit) { begin_xform(st, Mode::Move, pointer, false) }
        } else if mods.command {
            // Ctrl+click inserts on the active channel (or the curve under the pointer).
            if let Some(c) = active(st).or_else(|| hit_curve(st, m, chans, pointer)) {
                let n = norm(st, c);
                let f = m.f(pointer.x);
                let f = if st.curves.snap { f.round() } else { f };
                let v = m.v(pointer.y) / n.1 + n.0;
                if let Some(ch) = channel_mut(st, c).filter(|c| !c.locked) {
                    let id = ch.set_key(f, v.clamp(ch.min, ch.max));
                    st.curves.sel = HashSet::from([(c, id)]);
                    st.curves.active = Some(c);
                }
            }
        } else {
            // Shift adds the curve to the selected ones, or takes it out.
            let armed = handled(st);
            if !mods.shift { st.curves.sel.clear(); st.curves.picked.clear() }
            if let Some(c) = hit_curve(st, m, chans, pointer) { pick(st, c, mods.shift, false, chans) }
            st.curves.drag = Some(Drag::Box(pointer, armed));
        }
    }
    let down = ui.input(|i| i.pointer.any_down());
    if let Some(d) = st.curves.drag.take() {
        match &d {
            Drag::Pan => {
                let v = ui.input(|i| i.pointer.delta());
                st.curves.center.0 -= v.x / m.s.0;
                st.curves.center.1 += v.y / m.s.1;
            }
            Drag::Zoom { at, f, v } => {
                // Sideways zooms the frames, up and down the values, each at its own speed.
                let d = ui.input(|i| i.pointer.delta());
                let [sx, sy] = st.prefs.graph_zoom;
                let c = &mut st.curves;
                c.scale = ((c.scale.0 * (d.x * 0.006 * sx).exp()).clamp(0.05, 400.0), (c.scale.1 * (-d.y * 0.006 * sy).exp()).clamp(1e-4, 1e5));
                c.center = (f - (at.x - m.r.center().x) / c.scale.0, v + (at.y - m.r.center().y) / c.scale.1);
            }
            Drag::Scrub => { st.stop(); st.frame = m.f(pointer.x).round().max(0.0) as usize }
            Drag::Box(a, armed) => if !down {
                let r = Rect::from_two_pos(*a, pointer);
                for c in chans {
                    let n = norm(st, *c);
                    let ids: Vec<u32> = channel(st, *c).filter(|c| !c.locked).map_or(vec![], |ch| {
                        ch.keys.iter().filter(|k| r.contains(m.p(n, k.frame, k.value))).map(|k| k.id).collect()
                    });
                    // The handles in it, where their key is not.
                    let tips: Vec<(u32, bool)> = channel(st, *c).filter(|c| !c.locked).map_or(vec![], |ch| ch.keys.iter().enumerate().filter(|(_, k)| armed.contains(&(*c, k.id)) && !ids.contains(&k.id) && !whole(st, *c, k.id))
                        .flat_map(|(i, k)| arms(ch, i, st.curves.sel.contains(&(*c, k.id))).filter(|(h, ..)| r.contains(m.p(n, k.frame + h.0, k.value + h.1))).map(|a| (k.id, a.2)).collect::<Vec<_>>()).collect());
                    let e = &mut st.curves;
                    e.tips.retain(|t| t.0 != *c || !ids.contains(&t.1));
                    e.sel.extend(ids.into_iter().chain(tips.iter().map(|t| t.0)).map(|k| (*c, k)));
                    e.tips.extend(tips.into_iter().map(|t| (*c, t.0, t.1)));
                }
                follow(st);
            },
        }
        if down { st.curves.drag = Some(d) }
    }
    if st.curves.xform.is_some() {
        if pointer.distance(st.curves.xform.as_ref().map_or(pointer, |x| x.origin)) > 2.0 { update_xform(st, m, pointer, snap) }
        if ui.input(|i| i.key_pressed(K::Escape)) { cancel_xform(st) } else if !down { end_xform(st) }
    }
    if resp.hovered() && !ui.ctx().wants_keyboard_input() { shortcuts(ui, st, pointer, chans) }
}

fn cancel_xform(st: &mut Studio) {
    if let Some(x) = st.curves.xform.take() {
        for (c, old) in x.before { if let Some(ch) = channel_mut(st, c) { *ch = old } }
    }
}

fn shortcuts(ui: &mut Ui, st: &mut Studio, pointer: Pos2, chans: &[Chan]) {
    let hit = |m, k| ui.input_mut(|i| i.consume_key(m, k));
    let (none, cmd, shift) = (Modifiers::NONE, Modifiers::COMMAND, Modifiers::SHIFT);
    // egui turns Ctrl+C / Ctrl+V into clipboard events
    let (c, v) = ui.input(|i| (
        i.events.iter().any(|e| matches!(e, egui::Event::Copy)), i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))),
    ));
    // Modifiers taken from the Curve panel are given to the curves selected here.
    crate::modifier_panel::clipboard(ui, st, false);
    if c { copy(st) }
    if v && st.sheet.last == crate::timeline::Held::Curves { paste(st, false) }
    if hit(cmd | shift, K::V) { paste(st, true) }
    if hit(shift, K::D) { duplicate(st); begin_xform(st, Mode::Move, pointer, true) }
    if hit(none, K::G) && !st.curves.sel.is_empty() { begin_xform(st, Mode::Move, pointer, true) }
    if hit(none, K::R) && !st.curves.sel.is_empty() { begin_xform(st, Mode::Rotate, pointer, true) }
    if hit(none, K::S) && !st.curves.sel.is_empty() { begin_xform(st, Mode::Scale, pointer, true) }
    if hit(none, K::Delete) || hit(none, K::X) { delete(st) }
    if hit(Modifiers::ALT, K::A) { st.curves.sel.clear() }
    if hit(none, K::Home) | hit(none, K::Period) { st.curves.home = true }
    if hit(none, K::I) { insert_at_playhead(st) }
    if hit(none, K::A) {
        let all: Vec<_> = chans.iter().filter_map(|c| Some((*c, channel(st, *c).filter(|c| !c.locked)?)))
            .flat_map(|(c, ch)| ch.keys.iter().map(move |k| (c, k.id)).collect::<Vec<_>>()).collect();
        let full = st.curves.tips.is_empty();
        st.curves.tips.clear();
        if full && st.curves.sel.len() == all.len() { st.curves.sel.clear() } else { st.curves.sel = all.into_iter().collect(); follow(st) }
    }
    if hit(none, K::T) {
        let cur = first(st).map(|k| k.interp);
        let next = Interp::ALL[cur.and_then(|c| Interp::ALL.iter().position(|x| *x == c)).map_or(0, |i| (i + 1) % 3)];
        each(st, |k| k.interp = next);
    }
    if hit(none, K::V) {
        let cur = first(st).map(|k| k.rt);
        let next = Handle::ALL[cur.and_then(|c| Handle::ALL.iter().position(|x| *x == c)).map_or(0, |i| (i + 1) % 4)];
        each(st, |k| { k.lt = next; k.rt = next });
    }
}

fn first(st: &Studio) -> Option<Key> {
    let (c, id) = marked(st).into_iter().next()?;
    channel(st, c)?.keys.iter().find(|k| k.id == id).cloned()
}
/// Edit every selected key on unlocked channels.
fn each(st: &mut Studio, mut f: impl FnMut(&mut Key)) {
    let on = marked(st);
    for c in on.iter().map(|s| s.0).collect::<HashSet<_>>() {
        let ids: Vec<u32> = on.iter().filter(|s| s.0 == c).map(|s| s.1).collect();
        if let Some(ch) = channel_mut(st, c).filter(|c| !c.locked) {
            for k in ch.keys.iter_mut().filter(|k| ids.contains(&k.id)) { f(k) }
            ch.refresh();
        }
    }
}
fn delete(st: &mut Studio) {
    for (c, id) in std::mem::take(&mut st.curves.sel) {
        if let Some(ch) = channel_mut(st, c).filter(|c| !c.locked) { ch.keys.retain(|k| k.id != id); ch.refresh() }
    }
}
fn selected(st: &Studio) -> Vec<(Chan, Key)> {
    keys_of(st, &st.curves.sel)
}
fn keys_of(st: &Studio, on: &HashSet<(Chan, u32)>) -> Vec<(Chan, Key)> {
    on.iter().filter_map(|(c, id)| Some((*c, channel(st, *c)?.keys.iter().find(|k| k.id == *id)?.clone()))).collect()
}
fn copy(st: &mut Studio) { let v = selected(st); if !v.is_empty() { st.curves.clip = v; st.sheet.held(crate::timeline::Held::Curves) } }
/// Paste with the earliest key at the playhead; flipped mirrors values around zero.
fn paste(st: &mut Studio, flip: bool) {
    let clip = st.curves.clip.clone();
    let Some(t0) = clip.iter().map(|c| c.1.frame).min_by(f32::total_cmp) else { return };
    // A single source channel pastes onto the active channel, like Blender.
    let one = clip.iter().all(|c| c.0 == clip[0].0);
    let mut sel = HashSet::new();
    for (c, mut k) in clip {
        let c = if one { active(st).unwrap_or(c) } else { c };
        k.frame += st.frame as f32 - t0;
        if flip { k.value = -k.value; k.l.1 = -k.l.1; k.r.1 = -k.r.1 }
        if let Some(ch) = channel_mut(st, c).filter(|c| !c.locked) { sel.insert((c, ch.insert(k))); }
    }
    st.curves.sel = sel;
}
fn duplicate(st: &mut Studio) {
    let keys = selected(st);
    let mut sel = HashSet::new();
    for (c, mut k) in keys {
        // Offset slightly so the copy does not replace its source before it is moved.
        k.frame += 0.02;
        if let Some(ch) = channel_mut(st, c).filter(|c| !c.locked) { sel.insert((c, ch.insert(k))); }
    }
    st.curves.sel = sel;
}
fn insert_at_playhead(st: &mut Studio) {
    let f = st.frame as f32;
    let list = match active(st) { Some(_) => chosen(st), None => shown(st) };
    for c in list { if let Some(ch) = channel_mut(st, c).filter(|c| !c.locked) { let v = ch.base(f); ch.set_key(f, v); } }
}

fn key_menu(ui: &mut Ui, st: &mut Studio) {
    let mut done = true;
    if icons::labeled(ui, &ic::KEY_HLT, "Insert keyframe  (I)").clicked() { insert_at_playhead(st) }
    else if icons::labeled(ui, &ic::COPYDOWN, "Copy  (Ctrl C)").clicked() { copy(st) }
    else if icons::labeled(ui, &ic::PASTEDOWN, "Paste  (Ctrl V)").clicked() { paste(st, false) }
    else if icons::labeled(ui, &ic::PASTEDOWN, "Paste flipped  (Ctrl Shift V)").clicked() { paste(st, true) }
    else if icons::labeled(ui, &ic::X, "Delete  (X)").clicked() { delete(st) }
    else { done = false }
    ui.separator();
    popup::flyout(ui, &ic::IPO_BEZIER, "Interpolation mode  (T)", |ui| for i in Interp::ALL {
        if icons::labeled(ui, interp_icon(i), &format!("{i:?}")).clicked() { each(st, |k| k.interp = i); popup::close(ui) }
    });
    popup::flyout(ui, &ic::IPO_EASE_IN_OUT, "Easing type", |ui| for e in [Easing::In, Easing::Out, Easing::InOut] {
        if icons::labeled(ui, easing_icon(e), &format!("{e:?}")).clicked() { each(st, |k| k.easing = e); popup::close(ui) }
    });
    popup::flyout(ui, &ic::HANDLE_AUTOCLAMPED, "Handle type  (V)", |ui| for h in Handle::ALL {
        if icons::labeled(ui, handle_icon(h), &format!("{h:?}")).clicked() { each(st, |k| { k.lt = h; k.rt = h }); popup::close(ui) }
    });
    popup::flyout(ui, &ic::MOD_MIRROR, "Mirror", |ui| {
        let f = st.frame as f32;
        if icons::labeled(ui, &ic::TIME, "By current frame").clicked() {
            each(st, |k| { k.frame = 2.0 * f - k.frame; let l = k.l; k.l = (-k.r.0, k.r.1); k.r = (-l.0, l.1); std::mem::swap(&mut k.lt, &mut k.rt) });
            popup::close(ui);
        }
        if icons::labeled(ui, &ic::ARROW_LEFTRIGHT, "By value zero").clicked() { each(st, |k| { k.value = -k.value; k.l.1 = -k.l.1; k.r.1 = -k.r.1 }); popup::close(ui) }
    });
    popup::flyout(ui, &ic::SNAP_ON, "Snap", |ui| {
        let f = st.frame as f32;
        if icons::labeled(ui, &ic::SNAP_ON, "To nearest frame").clicked() { each(st, |k| k.frame = k.frame.round()); popup::close(ui) }
        if icons::labeled(ui, &ic::TIME, "To current frame").clicked() { each(st, |k| k.frame = f); popup::close(ui) }
        if icons::labeled(ui, &ic::HANDLE_ALIGNED, "Flatten handles").clicked() {
            each(st, |k| { k.l.1 = 0.0; k.r.1 = 0.0; k.lt = Handle::Aligned; k.rt = Handle::Aligned });
            popup::close(ui);
        }
    });
    extrapolation(ui, st);
    step(ui, st);
    if done { popup::close(ui) }
}

fn extrapolation(ui: &mut Ui, st: &mut Studio) {
    popup::flyout(ui, &ic::FCURVE, "Extrapolation", |ui| for e in [Extrapolate::Constant, Extrapolate::Linear] {
        let list = chosen(st);
        let now = !list.is_empty() && list.iter().all(|c| channel(st, *c).is_some_and(|c| c.extrapolate == e));
        if ui.add(icons::button(ui, if e == Extrapolate::Constant { &ic::IPO_CONSTANT } else { &ic::IPO_LINEAR }, &format!("{e:?}")).rounding(popup::ROW).selected(now)).clicked() {
            for c in list { if let Some(ch) = channel_mut(st, c).filter(|c| !c.locked) { ch.extrapolate = e } }
            popup::close(ui);
        }
    });
}
fn step(ui: &mut Ui, st: &mut Studio) {
    popup::flyout(ui, &ic::IPO_CONSTANT, "Step", |ui| {
        let now = step_now(st);
        for (v, t) in [(0.0, "0 (Off)"), (1.0, "1  (on ones)"), (2.0, "2  (on twos)"), (3.0, "3"), (4.0, "4"), (6.0, "6")] {
            if ui.add(egui::Button::new(t).rounding(popup::ROW).selected(now == Some(v))).clicked() { set_step(st, v); popup::close(ui) }
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Custom");
            let mut v = now.unwrap_or(0.0);
            if ui.add(egui::DragValue::new(&mut v).range(0.0..=120.0).speed(0.1)).changed() { set_step(st, v) }
        });
    });
}

/// The step shared by those channels, if they share one.
fn step_now(st: &mut Studio) -> Option<f32> {
    let v: Vec<f32> = chosen(st).into_iter().filter_map(|c| channel_mut(st, c).map(|c| c.step)).collect();
    v.first().copied().filter(|a| v.iter().all(|b| b == a))
}
fn set_step(st: &mut Studio, v: f32) {
    let v = if v < 1.0 { 0.0 } else { v.min(120.0) };
    for c in chosen(st) { if let Some(ch) = channel_mut(st, c).filter(|c| !c.locked) { ch.step = v } }
}

/// A key with a handle selected alone, scaled by a number, for a picture.
#[cfg(test)]
pub fn sample_handles(st: &mut Studio) {
    let Some(c) = shown(st).into_iter().next() else { return };
    let k = channel(st, c).unwrap().keys[1].id;
    (st.curves.active, st.curves.sel, st.curves.tips, st.curves.home) = (Some(c), [(c, k)].into(), [(c, k, false)].into(), true);
    begin_xform(st, Mode::Scale, pos2(700.0, 700.0), true);
    st.curves.xform.as_mut().unwrap().typed.press(K::Num2, None);
}
#[cfg(test)]
impl CurveEd { pub fn view(&self) -> ((f32, f32), (f32, f32)) { (self.center, self.scale) } }
#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> (Studio, Chan, Map) {
        let mut st = Studio::new();
        let c = (Owner::Object(st.obj), 0);
        let ch = channel_mut(&mut st, c).unwrap();
        let a = ch.set_key(0.0, 0.0);
        ch.set_key(10.0, 50.0);
        st.curves.sel = HashSet::from([(c, a)]);
        let r = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0));
        (st, c, Map { r, c: (0.0, 0.0), s: (10.0, 2.0) })
    }
    #[test]
    fn drag_moves_frame_and_value_and_cancel_restores() {
        let (mut st, c, m) = setup();
        begin_xform(&mut st, Mode::Move, pos2(200.0, 200.0), false);
        update_xform(&mut st, m, pos2(231.0, 180.0), true);
        let k = &channel(&st, c).unwrap().keys[0];
        assert_eq!((k.frame, k.value), (3.0, 10.0));
        cancel_xform(&mut st);
        assert_eq!(channel(&st, c).unwrap().keys[0].frame, 0.0);
    }
    /// G, R and S on a key, on a handle alone, and with a number.
    #[test]
    fn handles_are_selected_and_the_influence_scaled() {
        use crate::typed::Typed;
        let (mut st, c, m) = setup();
        let ch = channel_mut(&mut st, c).unwrap();
        let mid = ch.set_key(5.0, 25.0);
        ch.move_handle(mid, false, (1.0, 10.0));
        let was = ch.key_mut(mid).unwrap().clone();
        st.curves.sel = [(c, mid)].into();
        let go = |st: &mut Studio, mode, axis, keys: &[K]| {
            begin_xform(st, mode, pos2(250.0, 150.0), true);
            let mut t = Typed::default();
            for k in keys { t.press(*k, None); }
            let x = st.curves.xform.as_mut().unwrap();
            (x.axis, x.typed) = (axis, t);
            update_xform(st, m, pos2(300.0, 100.0), true);
            let k = channel_mut(st, c).unwrap().key_mut(mid).unwrap().clone();
            cancel_xform(st);
            k
        };
        // The key alone: it stays, both handles grow along the same slope.
        let k = go(&mut st, Mode::Scale, None, &[K::Num2]);
        assert_eq!((k.frame, k.value, k.r, k.l.0), (5.0, 25.0, (2.0, 20.0), was.l.0 * 2.0));
        // Automatic handles stay as they were scaled.
        let a = channel(&st, c).unwrap().keys[0].clone();
        st.curves.sel = [(c, a.id)].into();
        begin_xform(&mut st, Mode::Scale, pos2(200.0, 100.0), true);
        update_xform(&mut st, m, pos2(200.0, 0.0), true);
        let b = channel(&st, c).unwrap().keys[0].clone();
        assert!((b.r.0 - a.r.0 * 2.0).abs() < 1e-3 && b.rt == Handle::Aligned, "{b:?}");
        cancel_xform(&mut st);
        // A handle alone: the other keeps its length and follows the slope.
        st.curves.sel = [(c, mid)].into();
        st.curves.tips = [(c, mid, false)].into();
        let k = go(&mut st, Mode::Scale, None, &[K::Num3]);
        assert_eq!((k.r, k.l.0, k.frame), ((3.0, 30.0), was.l.0, 5.0));
        let k = go(&mut st, Mode::Move, Some(false), &[K::Num5]);
        assert_eq!(k.r, (1.0, 15.0));
        // Turned as seen: 10 px along, 20 up, by 10 degrees against the clock.
        let k = go(&mut st, Mode::Rotate, None, &[K::Num1, K::Num0]);
        let (x, y) = (k.r.0 * 10.0, k.r.1 * 2.0);
        assert!((x.hypot(y) - 10f32.hypot(20.0)).abs() < 0.01 && (y.atan2(x) - 20f32.atan2(10.0) - 10f32.to_radians()).abs() < 1e-3, "{k:?}");
        // Two keys: about their middle, or each on its own.
        st.curves.tips.clear();
        st.curves.sel = [(c, a.id), (c, mid)].into();
        assert_eq!(go(&mut st, Mode::Scale, Some(true), &[K::Num3]).frame, 10.0);
        st.curves.each = true;
        let k = go(&mut st, Mode::Scale, None, &[K::Num2]);
        assert_eq!((k.frame, k.r), (5.0, (2.0, 20.0)));
        assert_eq!(channel_mut(&mut st, c).unwrap().key_mut(mid).unwrap().clone(), was, "cancelled");
    }
    /// The graph driven by real events.
    #[test]
    fn a_handle_is_picked_by_a_click_and_by_a_box() {
        let (mut st, c, _) = setup();
        st.curves.active = Some(c);
        st.curves.sel.clear();
        let id = channel(&st, c).unwrap().keys[1].id;
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut t = 0.0;
        let mut run = |st: &mut Studio, events: Vec<egui::Event>| {
            t += 0.5;
            let input = egui::RawInput { time: Some(t), screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 500.0))), events, ..Default::default() };
            let _ = ctx.run(input, |ctx| { egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| plot(ui, st)); });
        };
        for _ in 0..3 { run(&mut st, vec![]) }
        let at = |st: &Studio, f: f32, v: f32| Map { r: Rect::from_min_size(Pos2::ZERO, vec2(600.0, 500.0)), c: st.curves.center, s: st.curves.scale }.p((0.0, 1.0), f, v);
        let press = |pos, pressed| egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let k = channel(&st, c).unwrap().keys[1].clone();
        let tip = at(&st, k.frame + k.l.0, k.value + k.l.1);
        run(&mut st, vec![egui::Event::PointerMoved(tip)]);
        run(&mut st, vec![press(tip, true)]);
        run(&mut st, vec![press(tip, false)]);
        assert_eq!((st.curves.tips.clone(), st.curves.sel.clone()), ([(c, id, true)].into(), [(c, id)].into()));
        // S, then 2 and Enter.
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        for e in [K::S, K::Num2, K::Enter] { run(&mut st, vec![key(e)]) }
        assert!(!st.curves.modal());
        assert!((channel(&st, c).unwrap().keys[1].l.0 - k.l.0 * 2.0).abs() < 1e-3);
        // A box round the handle, then one round the key too.
        let k = channel(&st, c).unwrap().keys[1].clone();
        let (tip, key) = (at(&st, k.frame + k.l.0, k.value + k.l.1), at(&st, k.frame, k.value));
        for (a, b, tips) in [(tip + vec2(-12.0, 12.0), tip + vec2(12.0, -12.0), 1), (tip + vec2(-12.0, 12.0), key + vec2(12.0, -12.0), 0)] {
            run(&mut st, vec![egui::Event::PointerMoved(a)]);
            run(&mut st, vec![press(a, true)]);
            run(&mut st, vec![egui::Event::PointerMoved(b)]);
            run(&mut st, vec![press(b, false)]);
            assert_eq!((st.curves.tips.len(), st.curves.sel.clone()), (tips, [(c, id)].into()));
        }
    }
    #[test]
    fn dropping_on_another_key_replaces_it() {
        let (mut st, c, m) = setup();
        begin_xform(&mut st, Mode::Move, pos2(200.0, 200.0), false);
        update_xform(&mut st, m, pos2(300.0, 200.0), true);
        end_xform(&mut st);
        let ch = channel(&st, c).unwrap();
        assert_eq!(ch.keys.len(), 1);
        assert_eq!((ch.keys[0].frame, ch.keys[0].value), (10.0, 0.0));
    }
    #[test]
    fn locked_channels_ignore_edits() {
        let (mut st, c, m) = setup();
        channel_mut(&mut st, c).unwrap().locked = true;
        begin_xform(&mut st, Mode::Move, pos2(200.0, 200.0), false);
        update_xform(&mut st, m, pos2(300.0, 100.0), true);
        end_xform(&mut st);
        delete(&mut st);
        each(&mut st, |k| k.interp = Interp::Linear);
        assert_eq!(channel(&st, c).unwrap().keys.len(), 2);
        assert_eq!(channel(&st, c).unwrap().keys[0].interp, Interp::Bezier);
    }
    #[test]
    fn curves_are_selected_like_layers_and_with_their_keys() {
        let (mut st, a, _) = setup();
        let at = |i| (a.0, i);
        let order = listed(&st);
        pick(&mut st, at(1), false, false, &order);
        assert_eq!((chosen(&st), st.curves.sel.len()), (vec![at(1)], 0), "the keys of the curve let go too");
        pick(&mut st, at(3), true, false, &order);
        assert_eq!((chosen(&st), st.curves.active), (vec![at(1), at(3)], Some(at(3))));
        pick(&mut st, at(3), true, false, &order);
        assert_eq!((chosen(&st), st.curves.active), (vec![at(1)], Some(at(1))));
        pick(&mut st, at(4), false, true, &order);
        assert_eq!((chosen(&st), st.curves.active), (vec![at(1), at(2), at(3), at(4)], Some(at(1))));
        // A box round a key: its curve is the active one.
        st.curves.picked.clear();
        st.curves.sel = channel(&st, a).unwrap().keys.iter().map(|k| (a, k.id)).collect();
        follow(&mut st);
        assert_eq!((active(&st), chosen(&st)), (Some(a), vec![a]));
        // Another layer: its curves are not those selected.
        st.obj = st.project.camera;
        assert_eq!((active(&st), chosen(&st).len()), (None, 0));
    }
    #[test]
    fn curves_that_run_together_are_both_seen_and_both_reached() {
        let line: Vec<Pos2> = (0..40).map(|i| pos2(i as f32 * 3.0, 50.0)).collect();
        assert_eq!(seen_parts(&line, &[]), vec![&line[..]]);
        assert_eq!(seen_parts(&line, &[&line]).len(), 5, "dashes over the same line");
        let far: Vec<Pos2> = line.iter().map(|p| *p + vec2(0.0, 9.0)).collect();
        assert_eq!(seen_parts(&line, &[&far]), vec![&line[..]]);
        let (mut st, _, m) = setup();
        let both = [3, 4].map(|i| (Owner::Object(st.obj), i));
        for c in both { let c = channel_mut(&mut st, c).unwrap(); c.set_key(0.0, 0.0); c.set_key(8.0, 0.0); }
        for c in both {
            st.curves.active = Some(c);
            assert_eq!(hit_key(&st, m, &both, pos2(200.0, 200.0)).unwrap().0, c);
            assert_eq!(hit_curve(&st, m, &both, pos2(240.0, 200.0)), Some(c));
        }
    }
    #[test]
    fn copy_paste_flipped_and_duplicate() {
        let (mut st, c, _) = setup();
        let id = channel(&st, c).unwrap().keys[1].id;
        st.curves.sel = HashSet::from([(c, id)]);
        copy(&mut st);
        st.frame = 20;
        paste(&mut st, true);
        assert_eq!(channel(&st, c).unwrap().keys[2].value, -50.0);
        duplicate(&mut st);
        assert_eq!(channel(&st, c).unwrap().keys.len(), 4);
    }
    /// The Curve panel driven by real events; what is written in it.
    fn panel(ctx: &egui::Context, st: &mut Studio, events: Vec<egui::Event>) -> Vec<(String, Rect)> {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320.0, 900.0))), events, ..Default::default() };
        let out = ctx.run(input, |ctx| { egui::CentralPanel::default().show(ctx, |ui| side(ui, st)); });
        out.shapes.into_iter().filter_map(|s| if let egui::Shape::Text(t) = s.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect())) } else { None }).collect()
    }
    fn has(v: &[(String, Rect)], t: &str) -> bool { v.iter().any(|x| x.0 == t) }
    fn drag(ctx: &egui::Context, st: &mut Studio, text: &str, dx: f32) {
        let at = panel(ctx, st, vec![]).into_iter().find(|x| x.0 == text).unwrap_or_else(|| panic!("{text} is not written")).1.center();
        let press = |pos, pressed| egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        panel(ctx, st, vec![egui::Event::PointerMoved(at)]);
        panel(ctx, st, vec![press(at, true)]);
        for i in 1..=10 { panel(ctx, st, vec![egui::Event::PointerMoved(at + vec2(dx * i as f32 / 10.0, 0.0))]); }
        panel(ctx, st, vec![press(at + vec2(dx, 0.0), false)]);
        panel(ctx, st, vec![]);
    }
    #[test]
    fn the_panel_writes_the_values_of_the_selected_curves() {
        let (mut st, a, _) = setup();
        let b = (a.0, 1);
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        channel_mut(&mut st, b).unwrap().set_key(10.0, 7.0);
        // No key selected: the curve's value at the playhead, tried there without a key.
        st.curves.sel.clear();
        st.curves.active = Some(a);
        st.frame = 10;
        panel(&ctx, &mut st, vec![]);
        let v = panel(&ctx, &mut st, vec![]);
        assert!(has(&v, "Frame  11") && has(&v, "Value  50"), "{v:?}");
        st.frame = 5;
        let t = format!("Value  {}", (channel(&st, a).unwrap().base(5.0) * 1000.0).round() / 1000.0);
        drag(&ctx, &mut st, &t, 40.0);
        assert!(channel(&st, a).unwrap().held.is_some() && channel(&st, a).unwrap().keys.len() == 2);
        // Two curves: a value each.
        st.curves.picked = [a, b].into();
        st.frame = 10;
        let v = panel(&ctx, &mut st, vec![]);
        assert!(has(&v, "50") && has(&v, "7"), "{v:?}");
        // Several keys of a curve: both ends, moved together.
        st.curves.picked.clear();
        st.curves.sel = channel(&st, a).unwrap().keys.iter().map(|k| (a, k.id)).collect();
        assert!(has(&panel(&ctx, &mut st, vec![]), "Frame  1 … 11"));
        drag(&ctx, &mut st, "Value  0 … 50", 40.0);
        let k = &channel(&st, a).unwrap().keys;
        assert!(k[0].value > 5.0 && (k[1].value - k[0].value - 50.0).abs() < 0.01, "{k:?}");
        // Locked: written, and left alone.
        let was = k.clone();
        channel_mut(&mut st, a).unwrap().locked = true;
        let t = panel(&ctx, &mut st, vec![]).into_iter().find(|x| x.0.starts_with("Value")).unwrap().0;
        drag(&ctx, &mut st, &t, 40.0);
        assert_eq!(channel(&st, a).unwrap().keys, was);
    }
    #[test]
    fn a_key_of_the_timeline_brings_its_curves() {
        let (mut st, a, _) = setup();
        let (b, o) = ((a.0, 1), st.obj);
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        st.curves.sel.clear();
        channel_mut(&mut st, b).unwrap().set_key(10.0, 7.0);
        st.sheet.keys = [(o, 10)].into();
        let v = panel(&ctx, &mut st, vec![]);
        assert_eq!(chosen(&st), [a, b]);
        assert!(has(&v, "50") && has(&v, "7"), "{v:?}");
        // The first key is on one of them only, then both again.
        st.sheet.keys = [(o, 0)].into();
        assert!(has(&panel(&ctx, &mut st, vec![]), "Value  0"));
        each(&mut st, |k| k.interp = Interp::Linear);
        assert_eq!(channel(&st, a).unwrap().keys.iter().map(|k| k.interp).collect::<Vec<_>>(), [Interp::Linear, Interp::Bezier]);
        st.sheet.keys = [(o, 10)].into();
        panel(&ctx, &mut st, vec![]);
        assert_eq!(chosen(&st), [a, b]);
        // A curve picked here stays, with its own key only.
        let order = listed(&st);
        pick(&mut st, b, false, false, &order);
        st.sheet.keys = [(o, 0), (o, 10)].into();
        panel(&ctx, &mut st, vec![]);
        assert_eq!((chosen(&st), marked(&st).len()), (vec![b], 1));
        // Moved over another key, it replaces it.
        pick(&mut st, a, false, false, &order);
        st.sheet.keys = [(o, 0)].into();
        drag(&ctx, &mut st, "Frame  1", 100.0);
        let k = &channel(&st, a).unwrap().keys;
        assert_eq!((k.len(), k[0].value), (1, 0.0), "{k:?}");
    }
}

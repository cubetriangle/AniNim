//! The modifiers of the selected curves, as containers: added, moved over one another, folded,
//! hidden, removed, and copied from one curve to others.
//! The one on top acts last, on the result of those below it.
use crate::app::Studio;
use crate::curve_editor::{active, channel, channel_mut, chosen, Chan};
use crate::icon_data as ic;
use crate::icons;
use crate::modifiers::{ModKind, Modifier, Range, Wave};
use crate::timeline::Held;
use crate::widgets::{self, row};
use crate::{popup, theme};
use eframe::egui::{self, pos2, vec2, Align2, DragValue, FontId, Key, Modifiers, Rect, Sense, Stroke, Ui};
use std::collections::HashSet;

/// State of the containers. Modifiers go by their `uid`.
#[derive(Default)]
pub struct Mods {
    pub sel: HashSet<u64>,
    /// Where a selection with Shift starts.
    from: Option<u64>,
    folded: HashSet<u64>,
    /// The one held by its title, while it is moved.
    drag: Option<u64>,
    clip: Vec<Modifier>,
    /// Where each container was drawn last.
    #[cfg(test)]
    pub at: Vec<(u64, Rect)>,
}

fn stack(st: &Studio) -> Vec<Modifier> { active(st).and_then(|c| channel(st, c)).map_or(vec![], |c| c.modifiers.clone()) }
/// The selected containers, from the bottom of the stack to its top.
fn picked(st: &Studio) -> Vec<Modifier> { stack(st).into_iter().filter(|m| st.curves.mods.sel.contains(&m.uid)).collect() }
/// The curves that can be changed among the selected ones.
fn free(st: &Studio) -> Vec<Chan> { chosen(st).into_iter().filter(|c| channel(st, *c).is_some_and(|c| !c.locked)).collect() }

/// Place in `other` of the modifier `i` of `mine`: the same settings, and as many like it before.
fn twin(mine: &[Modifier], i: usize, other: &[Modifier]) -> Option<usize> {
    let rank = mine[..i].iter().filter(|m| **m == mine[i]).count();
    other.iter().enumerate().filter(|(_, m)| **m == mine[i]).nth(rank).map(|(j, _)| j)
}
/// Give the active curve this stack. The selected curves that carry the same modifiers follow:
/// what is one modifier on several curves is set, moved and removed once.
fn put(st: &mut Studio, new: Vec<Modifier>) {
    let Some(me) = active(st) else { return };
    let old = stack(st);
    if channel(st, me).is_none_or(|c| c.locked) { return }
    for c in free(st).into_iter().filter(|c| *c != me) {
        let Some(ch) = channel_mut(st, c) else { continue };
        let theirs = ch.modifiers.clone();
        if theirs == old {
            // The same stack: it stays the same, order included.
            ch.modifiers = new.iter().map(|m| match old.iter().position(|o| o.uid == m.uid) { Some(i) => Modifier { uid: theirs[i].uid, ..m.clone() }, None => m.copy() }).collect();
            continue;
        }
        let mut gone = HashSet::new();
        for (i, o) in old.iter().enumerate() {
            let Some(j) = twin(&old, i, &theirs) else { continue };
            match new.iter().find(|m| m.uid == o.uid) {
                None => { gone.insert(theirs[j].uid); }
                Some(m) if m != o => ch.modifiers[j] = Modifier { uid: theirs[j].uid, ..m.clone() },
                _ => {}
            }
        }
        ch.modifiers.retain(|m| !gone.contains(&m.uid));
    }
    if let Some(ch) = channel_mut(st, me) { ch.modifiers = new }
}
/// Put these on top of the modifiers of every selected curve, and select them.
fn add(st: &mut Studio, list: &[Modifier]) {
    let v = list.to_vec();
    crate::repeat::run(st, if v.len() > 1 { "Add modifiers" } else { "Add modifier" }, move |st| add_all(st, &v))
}
fn add_all(st: &mut Studio, list: &[Modifier]) {
    if list.is_empty() { return }
    let me = active(st);
    for c in free(st) {
        let made: Vec<Modifier> = list.iter().map(Modifier::copy).collect();
        if Some(c) == me { select(st, made.iter().map(|m| m.uid).collect()) }
        if let Some(ch) = channel_mut(st, c) { ch.modifiers.extend(made) }
    }
}
fn select(st: &mut Studio, v: HashSet<u64>) { st.curves.mods.from = v.iter().next().copied(); st.curves.mods.sel = v }
fn copy(st: &mut Studio) {
    let v = picked(st);
    if v.is_empty() { return }
    st.status = format!("{} modifier{} copied", v.len(), if v.len() > 1 { "s" } else { "" });
    st.curves.mods.clip = v;
    st.sheet.held(Held::Modifiers);
}
fn paste(st: &mut Studio) { let v = st.curves.mods.clip.clone(); add(st, &v) }
fn duplicate(st: &mut Studio) {
    let sel = st.curves.mods.sel.clone();
    let (mut new, mut made) = (vec![], HashSet::new());
    for m in stack(st) {
        let twice = sel.contains(&m.uid).then(|| m.copy());
        new.push(m);
        if let Some(m) = twice { made.insert(m.uid); new.push(m) }
    }
    if made.is_empty() { return }
    put(st, new);
    select(st, made);
}
fn remove(st: &mut Studio) {
    let sel = std::mem::take(&mut st.curves.mods.sel);
    let new: Vec<_> = stack(st).into_iter().filter(|m| !sel.contains(&m.uid)).collect();
    put(st, new);
}
/// Show or hide the selected ones together.
fn show_hide(st: &mut Studio) {
    let on = !picked(st).iter().any(|m| m.enabled);
    let sel = st.curves.mods.sel.clone();
    let new = stack(st).into_iter().map(|m| if sel.contains(&m.uid) { Modifier { enabled: on, ..m } } else { m }).collect();
    put(st, new);
}
/// Move the held one, with the other selected ones if it is selected, to the gap `to`: 0 is over
/// the container on top.
fn reorder(st: &mut Studio, held: u64, to: usize) {
    let sel = st.curves.mods.sel.clone();
    let moves = |m: &Modifier| m.uid == held || (sel.contains(&held) && sel.contains(&m.uid));
    let mut shown = stack(st);
    shown.reverse();
    let at = shown.iter().take(to).filter(|m| !moves(m)).count();
    let (moved, mut rest): (Vec<_>, Vec<_>) = shown.into_iter().partition(|m| moves(m));
    rest.splice(at..at, moved);
    rest.reverse();
    put(st, rest);
}
fn click(st: &mut Studio, uid: u64, ctrl: bool, shift: bool) {
    let order: Vec<u64> = stack(st).iter().map(|m| m.uid).collect();
    let at = |u: u64| order.iter().position(|o| *o == u);
    let e = &mut st.curves.mods;
    e.sel.retain(|u| order.contains(u));
    match (e.from.and_then(at), at(uid)) {
        (Some(a), Some(b)) if shift => e.sel = order[a.min(b)..=a.max(b)].iter().copied().collect(),
        _ if ctrl => { if !e.sel.remove(&uid) { e.sel.insert(uid); } e.from = Some(uid) }
        _ => { e.sel = [uid].into(); e.from = Some(uid) }
    }
}

/// Ctrl + C, X and V. `here`: over the panel, where they are for modifiers only. Over the curves,
/// they are as long as no key is selected or modifiers were copied last.
pub fn clipboard(ui: &Ui, st: &mut Studio, here: bool) {
    let mine = here || (st.curves.sel.is_empty() && !picked(st).is_empty());
    let given = here || st.sheet.last == Held::Modifiers;
    let (mut c, mut x, mut v) = (false, false, false);
    ui.input_mut(|i| i.events.retain(|e| {
        let (hit, own) = match e { egui::Event::Copy => (&mut c, mine), egui::Event::Cut => (&mut x, mine), egui::Event::Paste(_) => (&mut v, given), _ => return true };
        *hit |= own;
        !own
    }));
    if c || x { copy(st) }
    if x { remove(st) }
    if v { paste(st) }
}
fn shortcuts(ui: &Ui, st: &mut Studio) {
    if !ui.rect_contains_pointer(ui.clip_rect()) || ui.ctx().wants_keyboard_input() || st.modal() || active(st).is_none() { return }
    clipboard(ui, st, true);
    let hit = |m, k| ui.input_mut(|i| i.consume_key(m, k));
    if hit(Modifiers::COMMAND, Key::D) { duplicate(st) }
    if hit(Modifiers::COMMAND, Key::A) { let all = stack(st).iter().map(|m| m.uid).collect(); select(st, all) }
    if [Key::Delete, Key::Backspace, Key::X].into_iter().fold(false, |d, k| hit(Modifiers::NONE, k) || d) { remove(st) }
}

/// The rows of a right click on a container.
fn menu(ui: &mut Ui, st: &mut Studio) {
    let any = !picked(st).is_empty();
    let clip = !st.curves.mods.clip.is_empty();
    let mut done = false;
    let mut item = |ui: &mut Ui, on: bool, i: &icons::Icon, t: &str| { let hit = ui.add_enabled_ui(on, |ui| icons::labeled(ui, i, t)).inner.clicked(); done |= hit; hit };
    if item(ui, any, &ic::COPYDOWN, "Copy  (Ctrl C)") { copy(st) }
    if item(ui, any, &ic::X, "Cut  (Ctrl X)") { copy(st); remove(st) }
    if item(ui, clip, &ic::PASTEDOWN, "Paste  (Ctrl V)") { paste(st) }
    if item(ui, any, &ic::DUPLICATE, "Duplicate  (Ctrl D)") { duplicate(st) }
    if item(ui, any, &ic::HIDE_OFF, "Show / hide") { show_hide(st) }
    if item(ui, any, &ic::TRASH, "Delete  (Del)") { remove(st) }
    if done { popup::close(ui) }
}

const TITLE: f32 = 32.0;
/// The modifiers part of the Curve panel. Without a curve it is there, greyed.
pub fn ui(ui: &mut Ui, st: &mut Studio) {
    let on = !free(st).is_empty();
    ui.add_space(3.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        if ui.add_enabled_ui(on && !st.curves.mods.clip.is_empty(), |ui| icons::btn(ui, &ic::PASTEDOWN, "Paste on the selected curves  (Ctrl V)")).inner.clicked() { paste(st) }
        if ui.add_enabled_ui(!picked(st).is_empty(), |ui| icons::btn(ui, &ic::COPYDOWN, "Copy the selected modifiers  (Ctrl C)")).inner.clicked() { copy(st) }
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add_enabled_ui(on, |ui| icons::menu(ui, &ic::ADD, "Add modifier", |ui| {
            for k in ModKind::defaults() {
                if icons::labeled(ui, k.icon(), k.name()).clicked() { add(st, &[Modifier::new(k)]); ui.close_menu() }
            }
        })));
    });
    let locked = active(st).and_then(|c| channel(st, c)).is_none_or(|c| c.locked);
    // A darker tray, so that the containers stand over it.
    let tray = egui::Frame::none().fill(theme::canvas()).rounding(12.0).inner_margin(6.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add_enabled_ui(!locked, |ui| containers(ui, st));
    }).response;
    // The rest of the panel, below, lets go of the selected containers.
    let rest = Rect::from_min_max(pos2(tray.rect.min.x, tray.rect.max.y + 8.0), pos2(tray.rect.max.x, ui.clip_rect().max.y));
    if rest.is_positive() && ui.interact(rest, ui.id().with("below modifiers"), Sense::click()).clicked() { st.curves.mods.sel.clear() }
    shortcuts(ui, st);
}
fn containers(ui: &mut Ui, st: &mut Studio) {
    let before = stack(st);
    if before.is_empty() {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        ui.painter().text(r.center(), Align2::CENTER_CENTER, "No modifiers", FontId::proportional(12.0), if ui.is_enabled() { theme::dim() } else { theme::off() });
        return;
    }
    let (play, frames) = (st.project.play_range(), st.sheet.sel.map(|s| (s.a.min(s.b), s.a.max(s.b))));
    let others: Vec<Vec<Modifier>> = free(st).into_iter().filter(|c| Some(*c) != active(st)).filter_map(|c| Some(channel(st, c)?.modifiers.clone())).collect();
    let root = ui.id().with("modifier-menu");
    let mut after = before.clone();
    let mut gone = None;
    let mut rects = vec![];
    ui.spacing_mut().item_spacing.y = 6.0;
    for i in (0..after.len()).rev() {
        let m = &mut after[i];
        let shared = 1 + others.iter().filter(|o| twin(&before, i, o).is_some()).count();
        let uid = m.uid;
        let on = st.curves.mods.sel.contains(&uid);
        let held = st.curves.mods.drag == Some(uid);
        let edge = if on { Stroke::new(1.5_f32, theme::accent_hot()) } else { Stroke::new(1.0_f32, theme::outline()) };
        let out = ui.push_id(("modifier", uid), |ui| egui::Frame::none().fill(theme::card()).rounding(10.0).stroke(edge).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            if held { ui.multiply_opacity(0.5) }
            let open = !st.curves.mods.folded.contains(&uid);
            let hit = title(ui, m, open, on, shared);
            if hit.fold { if !st.curves.mods.folded.remove(&uid) { st.curves.mods.folded.insert(uid); } }
            if hit.remove { gone = Some(uid) }
            let keys = ui.input(|i| i.modifiers);
            if hit.bar.clicked() { click(st, uid, keys.command, keys.shift) }
            if hit.bar.secondary_clicked() {
                if !on { click(st, uid, false, false) }
                if let Some(p) = hit.bar.interact_pointer_pos() { popup::open(ui.ctx(), root, p) }
            }
            if hit.bar.drag_started_by(egui::PointerButton::Primary) { st.curves.mods.drag = Some(uid) }
            widgets::reveal(ui, ui.id().with("body"), open, |ui| {
                egui::Frame::none().inner_margin(egui::Margin { left: 11.0, right: 11.0, top: 7.0, bottom: 9.0 }).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.set_width(ui.available_width());
                    params_ui(ui, &mut m.kind);
                    widgets::slider(ui, "Influence", &mut m.influence, 0.0..=1.0);
                    range_ui(ui, &mut m.range, play, frames);
                });
            });
        }));
        rects.push(out.inner.response.rect);
    }
    #[cfg(test)]
    { st.curves.mods.at = before.iter().rev().map(|m| m.uid).zip(rects.iter().copied()).collect(); }
    if let Some(u) = gone { after.retain(|m| m.uid != u); st.curves.mods.sel.remove(&u); }
    // Compared by their settings, and by how many there are.
    if after != before { put(st, after) }
    moving(ui, st, &rects);
    popup::show(ui.ctx(), root, |ui| menu(ui, st));
}
/// The container held by its title: a line shows where it goes, Escape leaves it where it was.
fn moving(ui: &mut Ui, st: &mut Studio, rects: &[Rect]) {
    let Some(uid) = st.curves.mods.drag else { return };
    let (down, q, esc) = ui.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos(), i.key_pressed(Key::Escape)));
    let to = q.map_or(0, |q| rects.iter().filter(|r| r.center().y < q.y).count());
    if esc || !down {
        st.curves.mods.drag = None;
        if !esc { reorder(st, uid, to) }
        return;
    }
    let (Some(first), Some(last), Some(q)) = (rects.first(), rects.last(), q) else { return };
    let y = match to { 0 => first.min.y - 3.0, n if n >= rects.len() => last.max.y + 3.0, n => rects[n].min.y - 3.0 };
    ui.painter().hline(first.x_range(), y, Stroke::new(2.5_f32, theme::accent_hot()));
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    // Near an edge of the panel, it scrolls.
    let view = ui.clip_rect();
    let d = if q.y < view.min.y + 24.0 { 8.0 } else if q.y > view.max.y - 24.0 { -8.0 } else { 0.0 };
    if d != 0.0 { ui.scroll_with_delta(vec2(0.0, d)); ui.ctx().request_repaint() }
}

struct Hit { bar: egui::Response, fold: bool, remove: bool }
/// Title of a container: it is selected and moved by it.
fn title(ui: &mut Ui, m: &mut Modifier, open: bool, on: bool, shared: usize) -> Hit {
    let (r, bar) = ui.allocate_exact_size(vec2(ui.available_width(), TITLE), Sense::click_and_drag());
    bar.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, m.kind.name()));
    let base = if on { theme::mix(theme::widget(), theme::accent(), 0.45) } else if bar.hovered() { theme::hover() } else { theme::widget() };
    let low = if open { 0.0 } else { 9.0 };
    ui.painter().rect_filled(r.shrink(1.0), egui::Rounding { nw: 9.0, ne: 9.0, sw: low, se: low }, base);
    let ink = if !m.enabled { theme::dim() } else { theme::strong() };
    let spot = |n: &str, x: f32| {
        let b = ui.interact(Rect::from_center_size(pos2(x, r.center().y), vec2(24.0, TITLE - 4.0)), bar.id.with(n), Sense::click());
        let c = if b.hovered() { theme::strong() } else { theme::soft() };
        (b, c)
    };
    let (tri, tc) = spot("fold", r.min.x + 14.0);
    let (x, xc) = spot("remove", r.max.x - 16.0);
    let (eye, ec) = spot("eye", r.max.x - 40.0);
    let p = ui.painter();
    widgets::triangle(p, pos2(r.min.x + 14.0, r.center().y), bar.id, open, tc);
    icons::paint(p, pos2(r.min.x + 34.0, r.center().y), 16.0, m.kind.icon(), ink);
    icons::paint(p, pos2(r.max.x - 16.0, r.center().y), 16.0, &ic::X, xc);
    icons::paint(p, pos2(r.max.x - 40.0, r.center().y), 16.0, if m.enabled { &ic::HIDE_OFF } else { &ic::HIDE_ON }, ec);
    let mut end = r.max.x - 54.0;
    if shared > 1 {
        let g = p.layout_no_wrap(format!("{shared} curves"), FontId::proportional(11.0), theme::soft());
        end -= g.size().x + 2.0;
        p.galley(pos2(end, r.center().y - g.size().y / 2.0), g, theme::soft());
        end -= 6.0;
    }
    let name = Rect::from_min_max(pos2(r.min.x + 47.0, r.min.y), pos2(end.max(r.min.x + 47.0), r.max.y));
    p.with_clip_rect(name.intersect(ui.clip_rect())).text(name.left_center(), Align2::LEFT_CENTER, m.kind.name(), FontId::proportional(12.5), ink);
    if eye.on_hover_text("Show / hide").clicked() { m.enabled = !m.enabled }
    Hit { fold: tri.clicked() || bar.double_clicked(), remove: x.on_hover_text("Delete").clicked(), bar }
}

fn range_ui(ui: &mut Ui, range: &mut Option<Range>, play: (usize, usize), selected: Option<(usize, usize)>) {
    let mut on = range.is_some();
    widgets::check(ui, &mut on, "Frame range");
    if on != range.is_some() { let (a, b) = selected.unwrap_or(play); *range = on.then(|| Range::new(a, b)) }
    let Some(r) = range else { return };
    // Frames are counted from 1 everywhere on screen.
    let (mut a, mut b) = (r.start + 1.0, r.end + 1.0);
    let field = |ui: &mut Ui, label: &str, v: &mut f32, least: f32| row(ui, label, None, |ui| ui.add(DragValue::new(v).speed(0.2).range(least..=f32::MAX).max_decimals(0)).changed()).0;
    if field(ui, "Start", &mut a, 1.0) { r.start = a - 1.0; r.end = r.end.max(r.start) }
    if field(ui, "End", &mut b, 1.0) { r.end = b - 1.0; r.start = r.start.min(r.end) }
    field(ui, "Fade in", &mut r.fade_in, 0.0);
    field(ui, "Fade out", &mut r.fade_out, 0.0);
    if let Some((a, b)) = selected {
        if ui.button("Use selected frames").clicked() { *r = Range { fade_in: r.fade_in, fade_out: r.fade_out, ..Range::new(a, b) } }
    }
}

fn params_ui(ui: &mut Ui, k: &mut ModKind) {
    fn num(ui: &mut Ui, label: &str, v: &mut f32, speed: f64) {
        row(ui, label, None, |ui| ui.add(DragValue::new(v).speed(speed).max_decimals(3)));
    }
    fn opt(ui: &mut Ui, label: &str, v: &mut Option<f32>) {
        row(ui, label, None, |ui| {
            let mut on = v.is_some();
            widgets::check(ui, &mut on, "");
            if on != v.is_some() { *v = on.then_some(0.0) }
            if let Some(x) = v { ui.add(DragValue::new(x).speed(0.5)); }
        });
    }
    match k {
        ModKind::Noise { strength, scale, phase, offset } => {
            num(ui, "Strength", strength, 0.5);
            num(ui, "Scale", scale, 0.1);
            *scale = scale.max(0.01);
            num(ui, "Phase", phase, 0.05);
            num(ui, "Offset", offset, 0.25);
        }
        ModKind::Limits { min_x, max_x, min_y, max_y } => {
            opt(ui, "Min X", min_x);
            opt(ui, "Max X", max_x);
            opt(ui, "Min Y", min_y);
            opt(ui, "Max Y", max_y);
        }
        ModKind::Function { wave, amplitude, frequency, phase, offset, additive } => {
            row(ui, "Wave", None, |ui| egui::ComboBox::from_id_salt("wave").selected_text(format!("{wave:?}")).show_ui(ui, |ui| {
                for w in [Wave::Sine, Wave::Cosine, Wave::Triangle, Wave::Square] { ui.selectable_value(wave, w, format!("{w:?}")); }
            }));
            num(ui, "Amplitude", amplitude, 0.5);
            num(ui, "Frequency / 24 f", frequency, 0.02);
            num(ui, "Phase", phase, 0.02);
            num(ui, "Value offset", offset, 0.5);
            widgets::check(ui, additive, "Additive");
        }
        ModKind::Smooth { iterations } => {
            let mut v = *iterations as usize;
            widgets::slider_int(ui, "Iterations", &mut v, 1..=12);
            *iterations = v as u32;
        }
        ModKind::Cycles { before, after, mirror, with_offset } => {
            row(ui, "Before (0 = endless)", None, |ui| ui.add(DragValue::new(before)));
            row(ui, "After (0 = endless)", None, |ui| ui.add(DragValue::new(after)));
            widgets::check(ui, mirror, "Mirror");
            ui.add_enabled(!*mirror, widgets::Check::new(with_offset, "With offset"));
        }
    }
}

/// Two curves with keys and modifiers, `on` of them selected, for the pictures.
#[cfg(test)]
pub fn sample(st: &mut Studio, on: usize) {
    let list = [0, 1].map(|i| (crate::curve_editor::Owner::Object(st.obj), i));
    for (c, v) in list.into_iter().zip([[-200.0, 150.0, 40.0], [120.0, -90.0, 60.0]]) {
        for (f, v) in [0.0, 10.0, 22.0].into_iter().zip(v) { channel_mut(st, c).unwrap().set_key(f, v); }
    }
    st.curves.picked = list[..on].iter().copied().collect();
    st.curves.active = list[..on].first().copied();
    let [noise, _, wave, smooth, _] = ModKind::defaults();
    if on > 0 { add(st, &[Modifier { range: Some(Range::new(4, 14)), ..Modifier::new(noise) }]) }
    st.curves.picked.clear();
    if on > 0 { add(st, &[Modifier::new(smooth), Modifier { enabled: false, ..Modifier::new(wave) }]) }
    let v = stack(st);
    if let Some(m) = v.get(1) { st.curves.mods.folded.insert(m.uid); }
    if let Some(m) = v.get(2) { st.curves.mods.folded.insert(m.uid); }
    if let Some(m) = v.first() { st.curves.mods.sel = [m.uid].into() }
    st.curves.picked = list[..on].iter().copied().collect();
    if on == 1 { let k = channel(st, list[0]).unwrap().keys[1].id; st.curves.sel = [(list[0], k)].into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve_editor::Owner;
    /// The panel alone, driven by real events.
    struct Bench { ctx: egui::Context, t: f64 }
    impl Bench {
        fn new() -> Self { let ctx = egui::Context::default(); theme::apply(&ctx); Bench { ctx, t: 0.0 } }
        fn run(&mut self, st: &mut Studio, events: Vec<egui::Event>, modifiers: Modifiers) {
            self.t += 0.05;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 1400.0))), time: Some(self.t), events, modifiers, ..Default::default() };
            let _ = self.ctx.run(input, |ctx| { egui::CentralPanel::default().show(ctx, |ui| crate::curve_editor::side(ui, st)); });
        }
        fn to(&mut self, st: &mut Studio, q: egui::Pos2) { for _ in 0..2 { self.run(st, vec![egui::Event::PointerMoved(q)], Modifiers::NONE) } }
        fn press(&mut self, st: &mut Studio, pos: egui::Pos2, pressed: bool, modifiers: Modifiers) {
            self.run(st, vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers }], modifiers);
        }
        fn click(&mut self, st: &mut Studio, q: egui::Pos2, m: Modifiers) { self.to(st, q); self.press(st, q, true, m); self.press(st, q, false, m); for _ in 0..12 { self.run(st, vec![], Modifiers::NONE) } }
    }
    /// The title of the container of `uid`, away from its buttons.
    fn bar(st: &Studio, uid: u64) -> egui::Pos2 { let r = st.curves.mods.at.iter().find(|a| a.0 == uid).unwrap().1; pos2(r.min.x + 90.0, r.min.y + TITLE / 2.0) }
    #[test]
    fn containers_answer_the_pointer_and_the_keys() {
        let mut st = Studio::new();
        let (a, b) = ((Owner::Object(st.obj), 0), (Owner::Object(st.obj), 1));
        let mut e = Bench::new();
        // Without a curve the panel is drawn, and nothing can be added.
        for _ in 0..3 { e.run(&mut st, vec![], Modifiers::NONE) }
        st.curves.active = Some(a);
        for m in [noise(), smooth(), noise()] { add(&mut st, &[m]) }
        for _ in 0..12 { e.run(&mut st, vec![], Modifiers::NONE) }
        let ids: Vec<u64> = stack(&st).iter().map(|m| m.uid).collect();
        let [low, mid, top] = ids[..] else { panic!() };
        let y = |st: &Studio, u| bar(st, u).y;
        assert!(y(&st, top) < y(&st, mid) && y(&st, mid) < y(&st, low), "the last added is on top");
        let q = bar(&st, low);
        e.click(&mut st, q, Modifiers::NONE);
        assert_eq!(st.curves.mods.sel, [low].into());
        let q = bar(&st, top);
        e.click(&mut st, q, Modifiers::SHIFT);
        assert_eq!(st.curves.mods.sel.len(), 3, "Shift takes those between");
        let q = bar(&st, mid);
        e.click(&mut st, q, Modifiers::COMMAND);
        assert_eq!(st.curves.mods.sel, [low, top].into(), "Ctrl lets one go");
        // The eye, then the triangle.
        let r = st.curves.mods.at.iter().find(|a| a.0 == mid).unwrap().1;
        e.click(&mut st, pos2(r.max.x - 40.0, q.y), Modifiers::NONE);
        assert!(!stack(&st)[1].enabled);
        e.click(&mut st, pos2(r.min.x + 14.0, q.y), Modifiers::NONE);
        let folded = st.curves.mods.at.iter().find(|a| a.0 == mid).unwrap().1;
        assert!(folded.height() < TITLE + 4.0 && r.height() > 60.0, "{folded:?} {r:?}");
        // Drag the one below over the others.
        e.click(&mut st, q, Modifiers::NONE);
        let (from, to) = (bar(&st, mid), st.curves.mods.at[0].1.center_top());
        e.to(&mut st, from);
        e.press(&mut st, from, true, Modifiers::NONE);
        for i in 1..=6 { e.to(&mut st, from + (to - from) * (i as f32 / 6.0)) }
        e.press(&mut st, to, false, Modifiers::NONE);
        e.run(&mut st, vec![], Modifiers::NONE);
        assert_eq!(stack(&st).iter().map(|m| m.uid).collect::<Vec<_>>(), [low, top, mid]);
        // Cut here, paste on another curve; the frames of the timeline see none of it.
        let mut left = 0;
        let q = bar(&st, mid);
        e.to(&mut st, q);
        e.run(&mut st, vec![egui::Event::Cut], Modifiers::NONE);
        left += e.ctx.input(|i| i.events.len());
        assert_eq!(kinds(&st, a), ["Noise", "Noise"]);
        st.curves.active = Some(b);
        e.run(&mut st, vec![egui::Event::Paste("x".into())], Modifiers::NONE);
        left += e.ctx.input(|i| i.events.len());
        assert_eq!((kinds(&st, b), left), (vec!["Smooth"], 0));
        assert!(!channel(&st, b).unwrap().modifiers[0].enabled, "as it was");
        e.run(&mut st, vec![egui::Event::Key { key: Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }], Modifiers::NONE);
        assert!(kinds(&st, b).is_empty());
    }
    fn kinds(st: &Studio, c: Chan) -> Vec<&'static str> { channel(st, c).unwrap().modifiers.iter().map(|m| m.kind.name()).collect() }
    fn noise() -> Modifier { Modifier::new(ModKind::defaults()[0].clone()) }
    fn smooth() -> Modifier { Modifier::new(ModKind::defaults()[3].clone()) }
    /// Position X active, Position Y selected with it.
    fn two() -> (Studio, Chan, Chan) {
        let mut st = Studio::new();
        let (a, b) = ((Owner::Object(st.obj), 0), (Owner::Object(st.obj), 1));
        st.curves.active = Some(a);
        st.curves.picked = [a, b].into();
        (st, a, b)
    }
    #[test]
    fn one_modifier_on_two_curves_is_added_set_and_removed_once() {
        let (mut st, a, b) = two();
        add(&mut st, &[noise()]);
        assert_eq!((kinds(&st, a), kinds(&st, b)), (vec!["Noise"], vec!["Noise"]));
        assert_eq!(picked(&st).len(), 1, "the new one is selected");
        let mut v = stack(&st);
        v[0].influence = 0.5;
        put(&mut st, v);
        assert_eq!(channel(&st, b).unwrap().modifiers[0].influence, 0.5);
        // Set apart on its own curve, it is no longer the same one.
        channel_mut(&mut st, b).unwrap().modifiers[0].influence = 0.2;
        let mut v = stack(&st);
        v[0].enabled = false;
        put(&mut st, v);
        assert!(channel(&st, b).unwrap().modifiers[0].enabled);
        channel_mut(&mut st, b).unwrap().modifiers = stack(&st);
        remove(&mut st);
        assert_eq!((kinds(&st, a).len(), kinds(&st, b).len()), (0, 0));
    }
    #[test]
    fn a_selected_key_is_enough_and_locked_curves_are_left_alone() {
        let mut st = Studio::new();
        let (a, b) = ((Owner::Object(st.obj), 0), (Owner::Object(st.obj), 1));
        let k = channel_mut(&mut st, a).unwrap().set_key(0.0, 0.0);
        let l = channel_mut(&mut st, b).unwrap().set_key(0.0, 0.0);
        add(&mut st, &[noise()]);
        assert!(kinds(&st, a).is_empty(), "nothing selected, nothing changed");
        st.curves.sel = [(a, k), (b, l)].into();
        channel_mut(&mut st, b).unwrap().locked = true;
        add(&mut st, &[noise()]);
        assert_eq!((kinds(&st, a).len(), kinds(&st, b).len()), (1, 0));
    }
    #[test]
    fn containers_move_copy_and_paste_across_curves() {
        let (mut st, a, b) = two();
        st.curves.picked.clear();
        add(&mut st, &[noise()]);
        add(&mut st, &[smooth()]);
        let n = stack(&st)[0].uid;
        // Noise is shown under Smooth: over it, it acts last.
        reorder(&mut st, n, 0);
        assert_eq!(kinds(&st, a), ["Smooth", "Noise"]);
        reorder(&mut st, n, 1);
        assert_eq!(kinds(&st, a), ["Smooth", "Noise"], "dropped where it was");
        click(&mut st, n, false, false);
        copy(&mut st);
        duplicate(&mut st);
        assert_eq!(kinds(&st, a), ["Smooth", "Noise", "Noise"]);
        let ids: HashSet<u64> = stack(&st).iter().map(|m| m.uid).collect();
        assert_eq!(ids.len(), 3);
        st.curves.active = Some(b);
        paste(&mut st);
        paste(&mut st);
        assert_eq!(kinds(&st, b), ["Noise", "Noise"]);
        // What is selected on one curve is not on another.
        st.curves.active = Some(a);
        assert!(picked(&st).is_empty());
    }
}

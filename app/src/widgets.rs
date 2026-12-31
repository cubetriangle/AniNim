//! Shared controls: airy sliders, property rows, indentation, dot grid and centred rows.
use crate::icon_data as ic;
use crate::icons;
use crate::theme;
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, DragValue, FontId, Layout, Painter, Rect, Response, Sense, Ui, Vec2};
use std::ops::RangeInclusive;

/// Subtle workspace dots, slightly lighter than the background.
pub fn dots(p: &Painter, r: Rect, origin: Vec2, step: f32) { dots_of(p, r, origin, step, 1.8, theme::dot()) }
pub fn dots_of(p: &Painter, r: Rect, origin: Vec2, step: f32, radius: f32, color: Color32) {
    // A bounded number of dots: no step too small, no area too large.
    if !(step >= 4.0) || !r.is_finite() || r.width() * r.height() / (step * step) > 200_000.0 { return }
    let first = |min: f32, o: f32| min + (o - min).rem_euclid(step);
    let mut y = first(r.min.y, origin.y);
    while y < r.max.y {
        let mut x = first(r.min.x, origin.x);
        while x < r.max.x {
            p.circle_filled(pos2(x, y), radius, color);
            x += step;
        }
        y += step;
    }
}

pub fn to01(v: f32, r: &RangeInclusive<f32>, log: bool) -> f32 {
    let (a, b) = (*r.start(), *r.end());
    let t = if log && a > 0.0 { (v.max(a) / a).ln() / (b / a).ln() } else { (v - a) / (b - a) };
    t.clamp(0.0, 1.0)
}
pub fn from01(t: f32, r: &RangeInclusive<f32>, log: bool) -> f32 {
    let (a, b) = (*r.start(), *r.end());
    if log && a > 0.0 { a * (b / a).powf(t) } else { a + (b - a) * t }
}

/// The look of every slider: a fine line, filled up to a round knob it stops short of on both sides.
/// `t` is the place of the knob between `a` and `z`, `grow` (0 to 1) how much the pointer is on it,
/// `ink` the colour of the filled part, `rest` of the other, `k` the scale.
pub fn fine_line(p: &Painter, (a, z): (f32, f32), y: f32, t: f32, grow: f32, ink: Color32, rest: Color32, k: f32) {
    let x = a + (z - a) * t;
    let gap = (9.0 + grow) * k;
    let bar = |a: f32, z: f32, c: Color32| if a < z { p.rect_filled(Rect::from_min_max(pos2(a, y - 1.5 * k), pos2(z, y + 1.5 * k)), 1.5 * k, c); };
    bar(x + gap, z, rest);
    bar(a, x - gap, ink);
    p.circle_stroke(pos2(x, y), (5.0 + grow) * k, egui::Stroke::new(2.0 * k, ink));
    p.circle_filled(pos2(x, y), 2.0 * k * grow, theme::strong());
}
/// How much the pointer is on a slider, eased from 0 to 1.
pub fn grow(ui: &Ui, resp: &Response, hot: bool) -> f32 { ui.ctx().animate_bool_with_time(resp.id.with("hot"), hot, 0.1) }
pub fn slider_ink(on: bool, hot: bool) -> Color32 { if !on { theme::off() } else if hot { theme::accent_hot() } else { theme::accent() } }

/// The draggable track.
pub fn track(ui: &mut Ui, v: &mut f32, r: &RangeInclusive<f32>, log: bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(ui.available_width().max(24.0), 15.0), Sense::click_and_drag());
    // The knob keeps its whole radius inside the row.
    let (x0, x1) = (rect.min.x + 7.0, rect.max.x - 7.0);
    if let (true, Some(p)) = (resp.is_pointer_button_down_on() && ui.is_enabled(), resp.interact_pointer_pos()) {
        let t = ((p.x - x0) / (x1 - x0).max(1.0)).clamp(0.0, 1.0);
        let n = from01(t, r, log);
        if n != *v { *v = n; resp.mark_changed() }
    }
    let on = ui.is_enabled();
    let hot = on && (resp.hovered() || resp.is_pointer_button_down_on());
    fine_line(ui.painter(), (x0, x1), rect.center().y, to01(*v, r, log), grow(ui, &resp, hot), slider_ink(on, hot), theme::widget(), 1.0);
    resp
}

/// A box to tick, or a round choice, with its text: an outline that shows on every panel, and the
/// highlight colour once on.
pub struct Check<'a> { on: &'a mut bool, text: egui::WidgetText, round: bool }
impl<'a> Check<'a> { pub fn new(on: &'a mut bool, text: impl Into<egui::WidgetText>) -> Self { Check { on, text: text.into(), round: false } } }
pub fn check(ui: &mut Ui, on: &mut bool, text: impl Into<egui::WidgetText>) -> Response { ui.add(Check::new(on, text)) }
/// One choice among several: clicking it gives `v` its value.
pub fn radio<T: PartialEq>(ui: &mut Ui, v: &mut T, own: T, text: impl Into<egui::WidgetText>) -> Response {
    let mut on = *v == own;
    let r = ui.add(Check { on: &mut on, text: text.into(), round: true });
    if r.changed() { *v = own }
    r
}
impl egui::Widget for Check<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        const GAP: f32 = 7.0;
        let Check { on, text, round } = self;
        let said = text.text().to_string();
        let g = (!text.is_empty()).then(|| text.into_galley(ui, None, (ui.available_width() - SIZE - GAP).max(20.0), egui::TextStyle::Button));
        let size = vec2(SIZE + g.as_ref().map_or(0.0, |g| GAP + g.size().x), g.as_ref().map_or(SIZE, |g| g.size().y).max(ui.spacing().interact_size.y));
        let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
        // A choice already made stays made.
        if resp.clicked() && !(round && *on) { *on = !*on; resp.mark_changed() }
        let (value, enabled) = (*on, ui.is_enabled());
        let kind = if round { egui::WidgetType::RadioButton } else { egui::WidgetType::Checkbox };
        resp.widget_info(|| egui::WidgetInfo::selected(kind, enabled, value, &said));
        if !ui.is_rect_visible(rect) { return resp }
        let t = ui.ctx().animate_bool_with_time(resp.id, value, 0.1);
        let hot = enabled && (resp.hovered() || resp.has_focus());
        tick(ui.painter(), pos2(rect.min.x, rect.center().y), t, round, hot);
        if let Some(g) = g {
            let at = pos2(rect.min.x + SIZE + GAP, rect.center().y - g.size().y / 2.0);
            ui.painter().galley(at, g, if hot { theme::strong() } else { theme::text() });
        }
        resp
    }
}
const SIZE: f32 = 17.0;
/// The box itself, its left edge at `at`: empty at 0, ticked at 1.
pub fn tick(p: &egui::Painter, at: egui::Pos2, t: f32, round: bool, hot: bool) {
        let c = p.round_pos_to_pixels(pos2(at.x, at.y - SIZE / 2.0)) + Vec2::splat(SIZE / 2.0);
        let b = Rect::from_center_size(c, Vec2::splat(SIZE));
        let r = if round { SIZE / 2.0 } else { 5.0 };
        // The fade of a disabled part of the panel comes on top of these.
        let line = if hot { theme::soft() } else { theme::empty() };
        let full = if hot { theme::accent_hot() } else { theme::accent() };
        p.rect_filled(b, r, theme::mix(line, full, t));
        if t < 1.0 { p.rect_filled(b.shrink(1.5), r - 1.5, theme::mix(theme::sunk(), full, t)); }
        if t > 0.0 {
            let ink = theme::mix(full, theme::on_accent(), t);
            if round { p.circle_filled(c, 3.5 * t, ink); }
            else { p.add(egui::Shape::line([(-4.0, 0.2), (-1.3, 3.0), (4.1, -3.0)].map(|q| c + vec2(q.0, q.1) * (0.6 + 0.4 * t)).to_vec(), egui::Stroke::new(2.2_f32, ink))); }
        }
}

/// Compact slider for a header: a rounded field filled up to the value, the value written on it.
/// Drag along it (or click) to set, double-click for `reset`. `ink` is the colour the
/// value is written in.
pub fn pill(ui: &mut Ui, v: &mut f32, r: RangeInclusive<f32>, reset: f32, w: f32, text: &str, ink: Color32) -> Response {
    // As tall as the blend mode's list beside it, with the same corners.
    let (rect, mut resp) = ui.allocate_exact_size(vec2(w, ui.spacing().interact_size.y + 2.0), Sense::click_and_drag());
    let on = ui.is_enabled();
    if resp.double_clicked() && on { *v = reset; resp.mark_changed() }
    else if let (true, Some(p)) = (resp.is_pointer_button_down_on() && on, resp.interact_pointer_pos()) {
        let t = ((p.x - rect.min.x - 3.0) / (rect.width() - 6.0).max(1.0)).clamp(0.0, 1.0);
        let n = from01(t, &r, false).round();
        if n != *v { *v = n; resp.mark_changed() }
    }
    let hot = on && (resp.hovered() || resp.dragged());
    let p = ui.painter();
    let k = ui.visuals().widgets.inactive.rounding;
    p.rect_filled(rect, k, if hot { theme::mix(theme::widget(), theme::strong(), 0.06) } else { theme::widget() });
    let t = to01(*v, &r, false);
    if t > 0.0 {
        let fill = theme::mix(theme::widget(), if hot { theme::accent_hot() } else { theme::accent() }, match (on, theme::light()) { (true, false) => 0.55, (true, true) => 0.38, _ => 0.25 });
        let f = Rect::from_min_max(rect.min, pos2(rect.min.x + rect.width() * t, rect.max.y));
        p.with_clip_rect(f.intersect(p.clip_rect())).rect_filled(rect, k, fill);
    }
    let col = if !on { theme::dim() } else { ink };
    p.text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(11.5), col);
    resp
}

/// Label on the left, editable value on the right, slider centred underneath.
pub fn slider_full(ui: &mut Ui, label: &str, v: &mut f32, r: RangeInclusive<f32>, log: bool, key: Option<Key>) -> (bool, bool) {
    let mut changed = false;
    let mut clicked = false;
    let span = r.end() - r.start();
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        let k = row(ui, label, key, |ui| {
            let d = DragValue::new(v).range(r.clone()).speed((span / 400.0).clamp(0.002, 2.0)).max_decimals(2);
            ui.add_sized([56.0, 22.0], d).changed()
        });
        changed |= k.0;
        clicked = k.1;
        changed |= track(ui, v, &r, log).changed();
        ui.add_space(3.0);
    });
    (changed, clicked)
}
pub fn slider(ui: &mut Ui, label: &str, v: &mut f32, r: RangeInclusive<f32>) -> bool { slider_full(ui, label, v, r, false, None).0 }
pub fn slider_log(ui: &mut Ui, label: &str, v: &mut f32, r: RangeInclusive<f32>) -> bool { slider_full(ui, label, v, r, true, None).0 }
pub fn slider_int(ui: &mut Ui, label: &str, v: &mut usize, r: RangeInclusive<usize>) -> bool {
    let mut changed = false;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        changed |= row(ui, label, None, |ui| ui.add_sized([56.0, 22.0], DragValue::new(v).range(r.clone()).speed(0.1)).changed()).0;
        let mut f = *v as f32;
        if track(ui, &mut f, &(*r.start() as f32..=*r.end() as f32), false).changed() { *v = f.round() as usize; changed = true }
        ui.add_space(3.0);
    });
    changed
}

#[derive(Clone, Copy, PartialEq)]
pub enum Key { None, Animated, Keyed, Held }

/// One property line: name, value, then a small key button at the far right.
/// Returns (value result, key clicked).
pub fn row<R>(ui: &mut Ui, label: &str, key: Option<Key>, value: impl FnOnce(&mut Ui) -> R) -> (R, bool) {
    let mut clicked = false;
    let w = ui.available_width();
    let out = ui.allocate_ui_with_layout(vec2(w, 24.0), Layout::right_to_left(Align::Center), |ui| {
        if let Some(k) = key { clicked = key_button(ui, k) }
        let out = ui.scope(|ui| {
            if key == Some(Key::Held) { ui.visuals_mut().override_text_color = Some(theme::held()) }
            value(ui)
        }).inner;
        // The name takes what is left and is cut rather than overlapping the value.
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add(egui::Label::new(egui::RichText::new(label).color(theme::soft())).truncate());
        });
        out
    });
    (out.inner, clicked)
}
fn key_button(ui: &mut Ui, k: Key) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(14.0, 18.0), Sense::click());
    let icon = match k { Key::Keyed => &ic::DECORATE_KEYFRAME, Key::Animated | Key::Held => &ic::DECORATE_ANIMATE, Key::None => &ic::DECORATE };
    let c = if k == Key::Held { theme::held() } else if k != Key::None { theme::select() } else if resp.hovered() { theme::strong() } else { theme::dim() };
    icons::paint(ui.painter(), r.center(), 12.0, icon, c);
    resp.on_hover_text("Insert / remove keyframe").clicked()
}

/// One step of progressive indentation, with a faint guide line.
pub fn indent<R>(ui: &mut Ui, f: impl FnOnce(&mut Ui) -> R) -> R {
    const STEP: f32 = 12.0;
    let r = ui.available_rect_before_wrap();
    let inner = Rect::from_min_max(pos2(r.min.x + STEP, r.min.y), r.max);
    let out = ui.allocate_new_ui(egui::UiBuilder::new().max_rect(inner), f);
    let x = r.min.x + 5.0;
    ui.painter().vline(x, out.response.rect.y_range(), egui::Stroke::new(1.0_f32, theme::outline()));
    out.inner
}

/// Disclosure triangle that turns together with the body it controls.
pub fn triangle(p: &Painter, c: egui::Pos2, id: egui::Id, open: bool, col: Color32) {
    let t = p.ctx().animate_bool_with_time_and_easing(id.with("reveal"), open, 0.22, egui::emath::easing::quadratic_in_out);
    let a = t * std::f32::consts::FRAC_PI_2;
    let pts = [(4.0, 0.0), (-2.6, 4.0), (-2.6, -4.0)].iter().map(|(x, y)| c + egui::emath::Rot2::from_angle(a) * vec2(*x, *y)).collect();
    p.add(egui::Shape::convex_polygon(pts, col, egui::Stroke::NONE));
}
fn header(ui: &mut Ui, label: &str, icon: Option<&icons::Icon>, top: bool) -> (egui::collapsing_header::CollapsingState, Response) {
    let id = ui.make_persistent_id(("fold", label));
    let s = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), if top { 24.0 } else { 22.0 }), Sense::click());
    let p = ui.painter_at(r);
    let hot = resp.hovered();
    triangle(&p, pos2(r.min.x + 6.0, r.center().y), s.id(), s.is_open(), if hot { theme::strong() } else { theme::dim() });
    let mut x = r.min.x + 17.0;
    if let Some(i) = icon { icons::paint(&p, pos2(x + 8.0, r.center().y), 16.0, i, theme::soft()); x += 22.0 }
    let (size, c) = if top { (13.0, theme::strong()) } else { (12.0, if hot { theme::strong() } else { theme::soft() }) };
    p.text(pos2(x, r.center().y), Align2::LEFT_CENTER, label, FontId::proportional(size), c);
    (s, resp)
}
/// Reveal contents by growing their real height, eased. Contents are laid out at full size and
/// clipped, and no spacing appears or disappears, so nothing around them ever jumps.
pub fn reveal(ui: &mut Ui, id: egui::Id, open: bool, f: impl FnOnce(&mut Ui)) {
    let t = ui.ctx().animate_bool_with_time_and_easing(id.with("reveal"), open, 0.22, egui::emath::easing::quadratic_in_out);
    if t <= 0.0 { return }
    let at = ui.cursor().min;
    let w = ui.available_width();
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(at, vec2(w, 1e5))).id_salt(id).layout(Layout::top_down(Align::Min)));
    // Last frame's height bounds the clip; a first frame starts closed and shows nothing.
    let last: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0);
    if t < 1.0 {
        let vis = Rect::from_min_max(pos2(f32::MIN, at.y), pos2(f32::MAX, at.y + last * t));
        c.set_clip_rect(ui.clip_rect().intersect(vis));
    }
    f(&mut c);
    let h = c.min_rect().height();
    ui.data_mut(|d| d.insert_temp(id, h));
    let shown = if t < 1.0 { last.min(h) * t } else { h };
    ui.advance_cursor_after_rect(Rect::from_min_size(at, vec2(w, shown)));
}
/// Header followed by an animated body, glued together without item spacing.
fn folding(ui: &mut Ui, label: &str, icon: Option<&icons::Icon>, f: impl FnOnce(&mut Ui)) {
    ui.vertical(|ui| {
        let gap = std::mem::replace(&mut ui.spacing_mut().item_spacing.y, 0.0);
        let (mut s, resp) = header(ui, label, icon, icon.is_some());
        if resp.clicked() { s.toggle(ui) }
        let (id, open) = (s.id(), s.is_open());
        s.store(ui.ctx());
        reveal(ui, id, open, |ui| {
            ui.spacing_mut().item_spacing.y = gap;
            ui.add_space(2.0);
            indent(ui, f);
        });
    });
}
/// Category of a property panel: one card holding the title and its contents, folding together.
pub fn section(ui: &mut Ui, icon: &icons::Icon, label: &str, f: impl FnOnce(&mut Ui)) {
    let frame = egui::Frame::none().fill(theme::card()).rounding(12.0).inner_margin(egui::Margin::symmetric(8.0, 5.0)).stroke(egui::Stroke::new(1.0_f32, theme::edge()));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        folding(ui, label, Some(icon), f);
    });
}
/// The strip that holds tabs: a sunken track, so that they read as tabs and not as buttons.
pub fn tabs<R>(ui: &mut Ui, f: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::none().fill(theme::canvas()).rounding(13.0).inner_margin(4.0).stroke(egui::Stroke::new(1.0_f32, theme::outline())).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| { ui.spacing_mut().item_spacing = vec2(4.0, 4.0); f(ui) }).inner
    }).inner
}
/// One tab: raised when it is not chosen, in the highlight colour when it is. `hint` follows the
/// name, fainter; without a width it is as wide as its text.
pub fn tab(ui: &mut Ui, icon: &icons::Icon, name: &str, hint: &str, on: bool, w: Option<f32>) -> Response {
    let c = if on { theme::on_accent() } else { theme::soft() };
    let g = ui.painter().layout_no_wrap(name.into(), FontId::proportional(13.0), c);
    let k = (!hint.is_empty()).then(|| ui.painter().layout_no_wrap(hint.into(), FontId::proportional(11.0), if on { c } else { theme::dim() }));
    let text = 24.0 + g.size().x + k.as_ref().map_or(0.0, |k| 9.0 + k.size().x);
    let (r, resp) = ui.allocate_exact_size(vec2(w.unwrap_or(text + 26.0), 34.0), Sense::click());
    let hot = resp.hovered();
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, name));
    let p = ui.painter_at(r);
    p.rect_filled(r, 10.0, if on { theme::accent() } else if hot { theme::hover() } else { theme::widget() });
    let ink = if hot && !on { theme::strong() } else { c };
    let x = r.center().x - text / 2.0;
    icons::paint(&p, pos2(x + 8.0, r.center().y), 17.0, icon, ink);
    let end = x + 24.0 + g.size().x + 9.0;
    p.galley_with_override_text_color(pos2(x + 24.0, r.center().y - g.size().y / 2.0), g, ink);
    if let Some(k) = k { let y = r.center().y - k.size().y / 2.0; p.galley(pos2(end, y), k, ink); }
    resp
}
/// Settings that belong together: their name, then a card.
pub fn group<R>(ui: &mut Ui, name: &str, f: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(8.0);
    ui.horizontal(|ui| { ui.add_space(4.0); ui.label(egui::RichText::new(name).size(13.5).strong().color(theme::strong())); });
    egui::Frame::none().fill(theme::card()).rounding(12.0).inner_margin(egui::Margin::symmetric(14.0, 11.0)).stroke(egui::Stroke::new(1.0_f32, theme::edge())).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 8.0;
        f(ui)
    }).inner
}
/// A line that explains the setting above it.
pub fn note(ui: &mut Ui, text: &str) { ui.add(egui::Label::new(egui::RichText::new(crate::shortcuts::shown(text)).size(11.5).color(theme::dim())).wrap()); }
/// One choice among a few, side by side in one control: value, name, what it does.
pub fn choose<T: PartialEq + Copy>(ui: &mut Ui, v: &mut T, all: &[(T, &str, &str)]) -> bool {
    let g: Vec<_> = all.iter().map(|(x, t, _)| ui.painter().layout_no_wrap((*t).into(), FontId::proportional(12.5), if x == v { theme::on_accent() } else { theme::soft() })).collect();
    let (r, whole) = ui.allocate_exact_size(vec2(g.iter().map(|g| g.size().x + 22.0).sum::<f32>() + 4.0, 26.0), Sense::hover());
    ui.painter().rect_filled(r, 9.0, theme::sunk());
    let (mut x, mut new) = (r.min.x + 2.0, false);
    for (i, ((to, _, tip), g)) in all.iter().zip(g).enumerate() {
        let b = Rect::from_min_size(pos2(x, r.min.y + 2.0), vec2(g.size().x + 22.0, 22.0));
        x = b.max.x;
        let resp = ui.interact(b, whole.id.with(i), Sense::click());
        let on = to == v;
        if on || resp.hovered() { ui.painter().rect_filled(b, 7.0, if on { theme::accent() } else { theme::hover() }); }
        ui.painter().galley(b.center() - g.size() / 2.0, g, theme::text());
        let resp = if tip.is_empty() { resp } else { resp.on_hover_text(*tip) };
        if resp.clicked() && !on { *v = *to; new = true }
    }
    new
}
/// Sub-category, one indentation step deeper.
pub fn sub(ui: &mut Ui, label: &str, f: impl FnOnce(&mut Ui)) { folding(ui, label, None, f) }

/// A horizontal row centred in the available width. The width is learnt from the previous frame.
pub fn centered<R>(ui: &mut Ui, id: &str, f: impl FnOnce(&mut Ui) -> R) -> R {
    let id = ui.id().with(("centered", id));
    let w: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0);
    let space = ((ui.available_width() - w) / 2.0).max(0.0);
    ui.horizontal(|ui| {
        let gap = std::mem::replace(&mut ui.spacing_mut().item_spacing.x, 0.0);
        ui.add_space(space);
        ui.spacing_mut().item_spacing.x = gap;
        let x = ui.cursor().min.x;
        let out = f(ui);
        let w = ui.min_rect().max.x - x;
        ui.data_mut(|d| d.insert_temp(id, w));
        out
    }).inner
}

/// Icons side by side: inline in a horizontal bar, on their own wrapped row in a panel.
pub fn cluster<R>(ui: &mut Ui, f: impl FnOnce(&mut Ui) -> R) -> R {
    if ui.layout().is_horizontal() { f(ui) } else { ui.horizontal_wrapped(f).inner }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Heights of a section over the frames after it is toggled.
    fn heights(open_first: bool) -> Vec<f32> {
        let ctx = egui::Context::default();
        let mut t = 0.0;
        let mut open = open_first;
        let mut out = vec![];
        for i in 0..60 {
            t += 1.0 / 60.0;
            if i == 20 { open = !open }
            let _ = ctx.run(egui::RawInput { time: Some(t), ..Default::default() }, |ctx| { egui::CentralPanel::default().show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let y = ui.cursor().min.y;
                reveal(ui, egui::Id::new("x"), open, |ui| for _ in 0..8 { ui.label("row"); });
                out.push(ui.cursor().min.y - y);
            }); });
        }
        out
    }
    #[test]
    fn folding_is_smooth_and_monotonic() {
        for first in [true, false] {
            let h = heights(first);
            let full = h.iter().copied().fold(0.0, f32::max);
            assert!(full > 60.0);
            let steps: Vec<f32> = h[19..].windows(2).map(|w| w[1] - w[0]).collect();
            assert!(steps.iter().all(|d| if first { *d <= 0.01 } else { *d >= -0.01 }), "one direction only: {steps:?}");
            // 0.22 s is 13 frames: no single frame may jump more than a fifth of the height.
            assert!(steps.iter().all(|d| d.abs() < full * 0.2), "no snap: {steps:?}");
            assert!((h[59] - if first { 0.0 } else { full }).abs() < 0.5);
        }
    }
    #[test]
    fn a_slider_reaches_both_ends_and_stays_still_when_disabled() {
        let ctx = egui::Context::default();
        let (mut v, mut t) = (30.0, 0.0);
        let mut run = |v: &mut f32, on: bool, events: Vec<egui::Event>| {
            t += 0.1;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 100.0))), time: Some(t), events, ..Default::default() };
            let _ = ctx.run(input, |ctx| { egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| ui.add_enabled_ui(on, |ui| track(ui, v, &(10.0..=80.0), false))); });
        };
        run(&mut v, true, vec![]);
        // The middle of the knob at each end, then in the middle, then a slider that is off.
        for (x, on, want) in [(7.0, true, 10.0), (193.0, true, 80.0), (100.0, true, 45.0), (7.0, false, 45.0)] {
            let pos = pos2(x, 7.0);
            run(&mut v, on, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] { run(&mut v, on, vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]) }
            assert!((v - want).abs() < 0.01, "at {x}: {v}");
        }
    }
    #[test]
    fn slider_mapping_is_reversible() {
        for (r, log) in [(0.0..=1.0, false), (1.0..=600.0, true), (-180.0..=180.0, false)] {
            for i in 0..=10 {
                let t = i as f32 / 10.0;
                assert!((to01(from01(t, &r, log), &r, log) - t).abs() < 1e-3);
            }
        }
    }
}

/// A window moves by its top only. Called before showing it: egui would otherwise move it from any
/// empty place inside. `head` is the height that holds it, or the title bar's when there is none given.
pub fn by_top(ctx: &egui::Context, id: egui::Id, head: Option<f32>) {
    let grab = id.with("move");
    if !ctx.is_being_dragged(grab) { return }
    // Settled once, when the drag starts: the window has not moved yet.
    if ctx.drag_started_id() == Some(grab) {
        let head = head.unwrap_or_else(|| {
            let s = ctx.style();
            ctx.fonts(|f| f.row_height(&egui::TextStyle::Heading.resolve(&s))) + s.spacing.window_margin.sum().y
        });
        let top = ctx.memory(|m| m.area_rect(id)).map_or(f32::MIN, |r| r.min.y);
        let (from, primary) = ctx.input(|i| (i.pointer.press_origin(), i.pointer.primary_down()));
        if !primary || from.is_none_or(|q| q.y > top + head) { ctx.stop_dragging(); return }
    }
    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
}

/// Where a finger scrolls: the lists on screen, and what in them is dragged in both directions.
#[derive(Clone, Default)]
struct Lists { pass: u64, all: Vec<(egui::LayerId, Rect, bool)>, held: Vec<Rect> }
fn lists<R>(ctx: &egui::Context, f: impl FnOnce(&mut Lists) -> R) -> R {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let l = d.get_temp_mut_or_default::<Lists>(egui::Id::new("finger lists"));
        if l.pass != pass { *l = Lists { pass, ..Default::default() } }
        f(l)
    })
}
/// A finger here moves the thing itself, up and down too: never the list around it.
pub fn holds(ui: &Ui, r: Rect) { lists(ui.ctx(), |l| l.held.push(r)) }
/// Whether a finger landing there scrolls: `Some(true)` sideways.
pub fn list_at(ctx: &egui::Context, q: egui::Pos2) -> Option<bool> {
    let layer = ctx.layer_id_at(q)?;
    let l: Lists = ctx.data(|d| d.get_temp(egui::Id::new("finger lists")))?;
    // Of the frame before.
    if l.pass + 2 < ctx.cumulative_pass_nr() || l.held.iter().any(|r| r.contains(q)) { return None }
    l.all.iter().rev().find(|(id, r, _)| *id == layer && r.contains(q)).map(|x| x.2)
}
/// A scroll area a finger scrolls from anywhere in it.
pub trait List { fn show_list<R>(self, ui: &mut Ui, f: impl FnOnce(&mut Ui) -> R) -> egui::scroll_area::ScrollAreaOutput<R>; }
impl List for egui::ScrollArea {
    fn show_list<R>(self, ui: &mut Ui, f: impl FnOnce(&mut Ui) -> R) -> egui::scroll_area::ScrollAreaOutput<R> {
        let o = self.show(ui, f);
        let more = o.content_size - o.inner_rect.size();
        if more.max_elem() > 1.0 { let (at, r) = (ui.layer_id(), o.inner_rect.intersect(ui.clip_rect())); lists(ui.ctx(), |l| l.all.push((at, r, more.x > more.y))) }
        o
    }
}

/// Inside a scroll area: the middle button pressed over it and dragged scrolls it up and down,
/// at the timeline's pan speed. True while it does.
pub fn middle_pan(ui: &mut Ui, id: &str, speed: f32) -> bool {
    let key = egui::Id::new(("middle-pan", id));
    let view = ui.clip_rect();
    let (start, down, delta) = ui.input(|i| (
        i.pointer.button_pressed(egui::PointerButton::Middle) && i.pointer.interact_pos().is_some_and(|q| view.contains(q)),
        i.pointer.middle_down(), i.pointer.delta(),
    ));
    let mut on: bool = ui.data(|d| d.get_temp(key)).unwrap_or(false);
    if start { on = true }
    if !down { on = false }
    ui.data_mut(|d| d.insert_temp(key, on));
    if on {
        let d = egui::vec2(0.0, delta.y * crate::timeline::PAN * speed);
        if d != egui::Vec2::ZERO { ui.scroll_with_delta_animation(d, egui::style::ScrollAnimation::none()) }
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        ui.ctx().request_repaint();
    }
    on
}

#[cfg(test)]
mod check_tests {
    use super::*;
    #[test]
    fn a_click_ticks_a_box_and_makes_a_choice() {
        let ctx = egui::Context::default();
        let (mut on, mut off, mut pick) = (false, false, 1);
        let mut at = [egui::Pos2::ZERO; 3];
        let mut said = vec![];
        let mut run = |events: Vec<egui::Event>| {
            let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| { egui::CentralPanel::default().show(ctx, |ui| {
                let a = check(ui, &mut on, "On");
                let b = ui.add_enabled(false, Check::new(&mut off, "Off"));
                let c = radio(ui, &mut pick, 2, "Two");
                // The words are part of the box.
                at = [a.rect.right_center() - vec2(3.0, 0.0), b.rect.left_center() + vec2(5.0, 0.0), c.rect.left_center() + vec2(5.0, 0.0)];
                if a.changed() || b.changed() || c.changed() { said.push((on, off, pick)) }
            }); });
            at
        };
        run(vec![]);
        for i in [0, 0, 1, 2, 2] {
            let q = run(vec![])[i];
            for pressed in [true, false] { run(vec![egui::Event::PointerMoved(q), egui::Event::PointerButton { pos: q, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]); }
        }
        assert_eq!(said, [(true, false, 1), (false, false, 1), (false, false, 2)]);
    }
}

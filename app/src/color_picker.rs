//! Round colour picker: a hue ring around a saturation / value disc.
use crate::widgets;
use eframe::egui::{self, pos2, vec2, Color32, Mesh, Pos2, Sense, Shape, Stroke, Ui};
use std::f32::consts::{SQRT_2, TAU};

/// Hue survives greys and blacks, which have none of their own.
#[derive(Clone, Copy, Default)]
pub struct State { hsv: [f32; 3], last: [u8; 4], part: u8,
    /// Last press, and whether it was at the same place as the one before: egui only looks at the time.
    press: Pos2, again: bool }

/// RGB (0..1) to hue, saturation, value (all 0..1): the one conversion used everywhere.
pub fn hsv(c: [f32; 3]) -> [f32; 3] {
    let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let d = mx - mn;
    let h = if d < 1e-6 { 0.0 } else if mx == c[0] { ((c[1] - c[2]) / d).rem_euclid(6.0) } else if mx == c[1] { (c[2] - c[0]) / d + 2.0 } else { (c[0] - c[1]) / d + 4.0 };
    [h / 6.0, if mx > 0.0 { d / mx } else { 0.0 }, mx]
}
/// Hue, saturation, value back to RGB (0..1).
pub fn from_hsv(h: [f32; 3]) -> [f32; 3] {
    [5.0, 3.0, 1.0].map(|n| {
        let k = (n + h[0] * 6.0).rem_euclid(6.0);
        h[2] - h[2] * h[1] * k.min(4.0 - k).clamp(0.0, 1.0)
    })
}
pub fn to_hsv(c: [u8; 4]) -> [f32; 3] { hsv([c[0], c[1], c[2]].map(|v| v as f32 / 255.0)) }
pub fn to_rgb(h: [f32; 3]) -> [u8; 3] { from_hsv(h).map(|v| (v * 255.0 + 0.5) as u8) }
/// Elliptical mapping between the unit disc and the [-1, 1] square.
fn disc_to_square(u: f32, v: f32) -> (f32, f32) {
    let (u2, v2, k) = (u * u, v * v, 2.0 * SQRT_2);
    let s = |x: f32| x.max(0.0).sqrt();
    (0.5 * (s(2.0 + u2 - v2 + k * u) - s(2.0 + u2 - v2 - k * u)), 0.5 * (s(2.0 - u2 + v2 + k * v) - s(2.0 - u2 + v2 - k * v)))
}
fn square_to_disc(x: f32, y: f32) -> (f32, f32) { (x * (1.0 - y * y / 2.0).sqrt(), y * (1.0 - x * x / 2.0).sqrt()) }

/// Saturation and value of the pure colour near a point of the unit disc: white, black or the hue itself.
/// Black is the whole bottom edge, and keeps the saturation `s`. Nothing in between.
fn pure(u: f32, v: f32, s: f32) -> Option<[f32; 2]> {
    const NEAR: f32 = 0.5;
    const C: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let to = |x: f32, y: f32| (u - x).hypot(v - y);
    let black = if v >= u.abs() { 1.0 - u.hypot(v) } else { to(C.copysign(u), C) };
    [(to(-C, -C), [0.0, 1.0]), (to(C, -C), [1.0, 1.0]), (black, [s, 0.0])].into_iter().filter(|k| k.0 < NEAR).min_by(|a, b| a.0.total_cmp(&b.0)).map(|k| k.1)
}

fn col(c: [u8; 3]) -> Color32 { Color32::from_rgb(c[0], c[1], c[2]) }

/// The state follows a colour changed elsewhere.
fn follow(st: &mut State, c: &[u8; 4]) {
    if st.last != *c {
        let n = to_hsv(*c);
        // Greys keep the previous hue, black also keeps the saturation.
        st.hsv = [if n[1] > 0.0 && n[2] > 0.0 { n[0] } else { st.hsv[0] }, if n[2] > 0.0 { n[1] } else { st.hsv[1] }, n[2]];
        st.last = *c;
    }
}
/// Centred in the available width, at most `most` wide. Returns true when the colour changed.
pub fn show(ui: &mut Ui, st: &mut State, c: &mut [u8; 4], most: f32) -> bool { show_with(ui, st, c, most, &mut |_| {}) }
/// The same; `extra` is given the wheel and the swatch under it, for a menu of their own.
pub fn show_with(ui: &mut Ui, st: &mut State, c: &mut [u8; 4], most: f32, extra: &mut dyn FnMut(&egui::Response)) -> bool {
    follow(st, c);
    let before = *c;
    let size = ui.available_width().min(most).clamp(110.0, 196.0);
    ui.vertical_centered(|ui| {
        let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click_and_drag());
        crate::widgets::holds(ui, rect);
        let o = rect.center();
        let (outer, inner) = (size / 2.0, size / 2.0 - 15.0);
        let disc = inner - 8.0;
        extra(&resp);
        if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down())) {
            let d = p - o;
            if ui.input(|i| i.pointer.primary_pressed()) {
                st.part = if d.length() > inner - 4.0 { 1 } else { 2 };
                st.again = st.press.distance(p) < 16.0;
                st.press = p;
            }
            if st.part == 1 { st.hsv[0] = (d.angle() / TAU).rem_euclid(1.0) } else if st.part == 2 {
                let k = (d.length() / disc).max(1.0);
                let (x, y) = disc_to_square(d.x / disc / k, d.y / disc / k);
                st.hsv[1] = ((x + 1.0) / 2.0).clamp(0.0, 1.0);
                st.hsv[2] = ((1.0 - y) / 2.0).clamp(0.0, 1.0);
            }
        }
        // A double click near white, black or the pure colour goes right onto it.
        if resp.double_clicked() && st.part == 2 && st.again {
            let d = (st.press - o) / disc;
            let d = d / d.length().max(1.0);
            if let Some([s, v]) = pure(d.x, d.y, st.hsv[1]) { st.hsv[1] = s; st.hsv[2] = v }
        }
        let p = ui.painter_at(rect.expand(2.0));
        let dir = |a: f32| vec2(a.cos(), a.sin());
        const N: u32 = 96;
        // A one pixel transparent fringe on every edge antialiases the meshes.
        let soft = 1.0 / ui.ctx().pixels_per_point();
        let mut m = Mesh::default();
        for i in 0..=N {
            let t = i as f32 / N as f32;
            let c = col(to_rgb([t, 1.0, 1.0]));
            let d = dir(t * TAU);
            for (r, c) in [(outer, Color32::TRANSPARENT), (outer - soft, c), (inner + soft, c), (inner, Color32::TRANSPARENT)] { m.colored_vertex(o + d * r, c) }
            if i > 0 { for j in 0..3 { let k = i * 4 + j; m.add_triangle(k - 4, k - 3, k); m.add_triangle(k - 3, k, k + 1) } }
        }
        p.add(Shape::mesh(m));
        let at = |u: f32, v: f32| { let (x, y) = disc_to_square(u, v); col(to_rgb([st.hsv[0], ((x + 1.0) / 2.0).clamp(0.0, 1.0), ((1.0 - y) / 2.0).clamp(0.0, 1.0)])) };
        const R: u32 = 14;
        const A: u32 = 64;
        let mut m = Mesh::default();
        for r in 0..=R + 1 {
            for a in 0..=A {
                let d = dir(a as f32 / A as f32 * TAU);
                let k = (r.min(R) as f32) / R as f32;
                let c = if r > R { Color32::TRANSPARENT } else { at(d.x * k, d.y * k) };
                m.colored_vertex(o + d * (k * (disc - soft) + if r > R { soft } else { 0.0 }), c);
                if r > 0 && a > 0 { let k = r * (A + 1) + a; m.add_triangle(k - A - 2, k - A - 1, k - 1); m.add_triangle(k - A - 1, k - 1, k) }
            }
        }
        p.add(Shape::mesh(m));
        let knob = |q: Pos2, c: Color32| { p.circle(q, 7.0, c, Stroke::new(2.0_f32, Color32::WHITE)); };
        knob(o + dir(st.hsv[0] * TAU) * ((outer + inner) / 2.0), col(to_rgb([st.hsv[0], 1.0, 1.0])));
        let (u, v) = square_to_disc(st.hsv[1] * 2.0 - 1.0, 1.0 - st.hsv[2] * 2.0);
        knob(pos2(o.x + u * disc, o.y + v * disc), col(to_rgb(st.hsv)));
    });
    let n = to_rgb(st.hsv);
    // Rounding must not change a colour nobody touched.
    if to_hsv(*c) != st.hsv && n != [c[0], c[1], c[2]] { *c = [n[0], n[1], n[2], c[3]] }
    ui.add_space(6.0);
    widgets::centered(ui, "hex", |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
        extra(&resp);
        ui.painter().rect(r, 12.0, col([c[0], c[1], c[2]]), Stroke::new(1.0_f32, crate::theme::empty()));
        let id = ui.id().with("hexbuf");
        let shown = format!("{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
        let mut t: String = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| shown.clone());
        let e = ui.add(egui::TextEdit::singleline(&mut t).margin(egui::vec2(8.0, 4.0)).desired_width(76.0).char_limit(7).prefix_hash());
        if e.changed() { if let Some(v) = parse_hex(&t) { *c = [v[0], v[1], v[2], c[3]] } }
        // The buffer only lives while typing, so the field follows the wheel otherwise.
        if e.has_focus() { ui.data_mut(|d| d.insert_temp(id, t)) } else { ui.data_mut(|d| d.remove::<String>(id)) }
    });
    if *c != before { if to_rgb(st.hsv) == [c[0], c[1], c[2]] { st.last = *c } true } else { false }
}

/// Round swatch that opens the same wheel in a popover.
pub fn button(ui: &mut Ui, id: impl std::hash::Hash, c: &mut [u8; 3]) -> bool {
    let id = ui.id().with(("round picker", id));
    let (r, resp) = ui.allocate_exact_size(vec2(46.0, 22.0), Sense::click());
    ui.painter().rect(r, 11.0, col(*c), Stroke::new(1.5_f32, if resp.hovered() { crate::theme::strong() } else { crate::theme::outline() }));
    if resp.clicked() { ui.memory_mut(|m| m.toggle_popup(id)) }
    let mut changed = false;
    let side = if r.max.y + 270.0 > ui.ctx().screen_rect().max.y { egui::AboveOrBelow::Above } else { egui::AboveOrBelow::Below };
    egui::popup_above_or_below_widget(ui, id, &resp, side, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        ui.set_width(212.0);
        let mut st: State = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        let mut k = [c[0], c[1], c[2], 255];
        if show(ui, &mut st, &mut k, 196.0) { *c = [k[0], k[1], k[2]]; changed = true }
        ui.data_mut(|d| d.insert_temp(id, st));
    });
    changed
}

/// The fine line of the other sliders, showing what each of its places gives. `f` is asked for the colour
/// at 0..1, on a light or a dark square of a checkerboard. Returns the place just chosen.
fn gradient(ui: &mut Ui, t: f32, f: impl Fn(f32, bool) -> Color32) -> Option<f32> {
    const H: f32 = 5.0;
    // The knob is wider than the bar, and stays inside the panel at both ends.
    const KNOB: f32 = 6.5;
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width().max(40.0), 22.0), Sense::click_and_drag());
    let bar = egui::Rect::from_center_size(r.center(), vec2(r.width(), H));
    let k = H / 2.0;
    let (a, w) = (bar.min.x + KNOB, (bar.width() - 2.0 * KNOB).max(1.0));
    let new = resp.interact_pointer_pos().filter(|_| resp.is_pointer_button_down_on()).map(|p| ((p.x - a) / w).clamp(0.0, 1.0));
    let t = new.unwrap_or(t).clamp(0.0, 1.0);
    let half = |x: f32| { let d = (k - (x - bar.min.x).min(bar.max.x - x)).max(0.0); (k * k - d * d).max(0.0).sqrt() };
    let mut m = Mesh::default();
    let n = bar.width().ceil() as i32;
    for i in 0..n {
        let (x0, x1) = (bar.min.x + i as f32, (bar.min.x + (i + 1) as f32).min(bar.max.x));
        let c = |x: f32, light: bool| f(((x - a) / w).clamp(0.0, 1.0), light);
        for (row, s) in [(0, -1.0), (1, 1.0)] {
            let light = (i / 4 + row) % 2 == 0;
            let v = m.vertices.len() as u32;
            for (x, y) in [(x0, 0.0), (x1, 0.0), (x0, half(x0)), (x1, half(x1))] { m.colored_vertex(pos2(x, bar.center().y + s * y), c(x, light)) }
            m.add_triangle(v, v + 1, v + 2);
            m.add_triangle(v + 1, v + 2, v + 3);
        }
    }
    let p = ui.painter();
    let hot = resp.hovered() || resp.dragged();
    let q = pos2(a + w * t, bar.center().y);
    // It stops short of the knob on both sides, as they do.
    let row = r.intersect(p.clip_rect());
    for side in [egui::Rect::everything_left_of(q.x - KNOB - 3.0), egui::Rect::everything_right_of(q.x + KNOB + 3.0)] {
        let side = side.intersect(row);
        if side.is_positive() { p.with_clip_rect(side).add(Shape::mesh(m.clone())); }
    }
    // As the knobs of the wheel, a little smaller.
    p.circle(q, KNOB - 1.0 + if hot { 0.5 } else { 0.0 }, f(t, true), Stroke::new(2.0_f32, Color32::WHITE));
    new
}
/// A gradient with its name before it and its number after it, both kept in `v`.
fn line(ui: &mut Ui, name: &str, v: &mut f32, most: f32, unit: &str, f: impl Fn(f32, bool) -> Color32) -> bool {
    const BOX: f32 = 50.0;
    let mut hit = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        // Room for the longest number, 100 %: a wider box would leave the panel.
        ui.spacing_mut().button_padding.x = 3.0;
        if !name.is_empty() {
            let (r, _) = ui.allocate_exact_size(vec2(10.0, 22.0), Sense::hover());
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, name, egui::FontId::proportional(12.5), crate::theme::soft());
        }
        ui.allocate_ui(vec2((ui.available_width() - 7.0 - BOX).max(40.0), 22.0), |ui| if let Some(t) = gradient(ui, *v / most, f) {
            let n = (t * most).round();
            if n != v.round() { *v = n; hit = true }
        });
        let mut n = v.round();
        if ui.add_sized([BOX, 22.0], egui::DragValue::new(&mut n).range(0.0..=most).speed(most / 250.0).max_decimals(0).suffix(unit)).changed() { *v = n; hit = true }
    });
    hit
}
/// Opacity, over a checkerboard.
pub fn alpha(ui: &mut Ui, c: &mut [u8; 4]) -> bool {
    let mut a = c[3] as f32 / 2.55;
    let k = *c;
    let hit = line(ui, "", &mut a, 100.0, " %", |t, light| crate::theme::mix(Color32::from_gray(if light { 0xd0 } else { 0x88 }), col([k[0], k[1], k[2]]), t));
    if hit { c[3] = (a * 2.55).round() as u8 }
    hit
}
/// The three numbers of a colour: hue, saturation and value, or red, green and blue.
pub fn channels(ui: &mut Ui, st: &mut State, c: &mut [u8; 4], by_hue: bool) -> bool {
    follow(st, c);
    let mut hit = false;
    for i in 0..3 {
        if by_hue {
            let (h, most) = (st.hsv, if i == 0 { 360.0 } else { 100.0 });
            let mut v = h[i] * most;
            // The hue is shown at its brightest: on a grey, every place would look the same.
            let at = |t: f32| if i == 0 { [t, 1.0, 1.0] } else { let mut k = h; k[i] = t; k };
            if line(ui, ["H", "S", "V"][i], &mut v, most, if i == 0 { "°" } else { " %" }, |t, _| col(to_rgb(at(t)))) {
                st.hsv[i] = v / most;
                let n = to_rgb(st.hsv);
                *c = [n[0], n[1], n[2], c[3]];
                st.last = *c;
                hit = true;
            }
        } else {
            let (k, mut v) = (*c, c[i] as f32);
            if line(ui, ["R", "G", "B"][i], &mut v, 255.0, "", |t, _| { let mut k = [k[0], k[1], k[2]]; k[i] = (t * 255.0).round() as u8; col(k) }) { c[i] = v as u8; hit = true }
        }
    }
    hit
}

trait Hash { fn prefix_hash(self) -> Self; }
impl Hash for egui::TextEdit<'_> { fn prefix_hash(self) -> Self { self.hint_text("rrggbb").font(egui::TextStyle::Monospace) } }

fn parse_hex(t: &str) -> Option<[u8; 3]> {
    let t = t.trim().trim_start_matches('#');
    if t.len() != 6 || !t.is_ascii() { return None }
    let n = u32::from_str_radix(t, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conversions_roundtrip() {
        for c in [[0, 0, 0, 255], [255, 255, 255, 255], [200, 45, 45, 255], [13, 130, 240, 255], [128, 128, 128, 9]] {
            assert_eq!(to_rgb(to_hsv(c)), [c[0], c[1], c[2]]);
        }
        for (x, y) in [(0.0, 0.0), (0.9, -0.9), (-0.5, 0.3), (0.2, 1.0)] {
            let (u, v) = square_to_disc(x, y);
            assert!(u.hypot(v) <= 1.001);
            let (a, b) = disc_to_square(u, v);
            assert!((a - x).abs() < 0.01 && (b - y).abs() < 0.01, "{x} {y} -> {a} {b}");
        }
        assert_eq!(parse_hex("#ff8000"), Some([255, 128, 0]));
        assert_eq!(parse_hex("xyz"), None);
    }
    /// Clicks on the wheel at places of the disc (1 = its edge), 0.1 s apart, and gives the colour left.
    fn clicks(from: [u8; 4], at: &[(f32, f32)]) -> [u8; 4] {
        let ctx = egui::Context::default();
        let (mut s, mut k, mut t, mut o) = (State::default(), from, 0.0, Pos2::ZERO);
        let mut run = |events: Vec<egui::Event>, o: &mut Pos2| {
            t += 0.05;
            let input = egui::RawInput { time: Some(t), events, screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0))), ..Default::default() };
            let _ = ctx.run(input, |ctx| { egui::CentralPanel::default().show(ctx, |ui| { show_with(ui, &mut s, &mut k, 196.0, &mut |r| if r.rect.width() > 100.0 { *o = r.rect.center() }); }); });
        };
        for _ in 0..3 { run(vec![], &mut o) }
        for (u, v) in at {
            let pos = o + vec2(*u, *v) * 75.0;
            for pressed in [true, false] {
                run(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }], &mut o);
            }
        }
        k
    }
    #[test]
    fn a_double_click_goes_onto_the_pure_colours() {
        let from = [200, 60, 60, 77];
        let (white, black, red, middle) = ((-0.6, -0.55), (0.1, 0.8), (0.6, -0.5), (0.0, -0.1));
        assert_eq!(clicks(from, &[white, white]), [255, 255, 255, 77]);
        assert_eq!(clicks(from, &[black, black]), [0, 0, 0, 77]);
        assert_eq!(clicks(from, &[red, red]), [255, 0, 0, 77]);
        // A single click, or two at different places, keep the colour pointed at.
        assert_ne!(clicks(from, &[white]), [255, 255, 255, 77]);
        assert_eq!(clicks(from, &[black, white]), clicks(from, &[white]));
        assert_eq!(clicks(from, &[middle, middle]), clicks(from, &[middle]));
        // The ring only turns the hue.
        assert_eq!(clicks(from, &[(0.0, 1.2), (0.0, 1.2)]), clicks(from, &[(0.0, 1.2)]));
        assert_ne!(clicks(from, &[(0.0, 1.2)]), from);
    }
    #[test]
    fn the_numbers_stay_inside_the_panel() {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        for w in [170.0, 216.0, 300.0] {
            let (mut s, mut k) = (State::default(), [255, 255, 255, 255]);
            for _ in 0..3 {
                let _ = ctx.run(Default::default(), |ctx| { egui::Area::new("a".into()).show(ctx, |ui| {
                    ui.set_width(w);
                    let r = ui.scope(|ui| { alpha(ui, &mut k); channels(ui, &mut s, &mut k, true); channels(ui, &mut s, &mut k, false); }).response.rect;
                    assert!(r.width() <= w + 0.5, "{} in {w}", r.width());
                }); });
            }
        }
    }
    #[test]
    fn showing_a_colour_never_changes_it() {
        let ctx = egui::Context::default();
        for c in [[0, 0, 0, 255], [1, 2, 3, 40], [77, 201, 13, 255], [128, 128, 128, 255]] {
            let (mut s, mut k) = (State::default(), c);
            for _ in 0..3 {
                let _ = ctx.run(Default::default(), |ctx| { egui::CentralPanel::default().show(ctx, |ui| assert!(!show(ui, &mut s, &mut k, 196.0) && !channels(ui, &mut s, &mut k, false) && !channels(ui, &mut s, &mut k, true) && !alpha(ui, &mut k))); });
            }
            assert_eq!(k, c);
        }
    }
}

//! The Export window: the film as it will be written, played over its own timeline, on the left;
//! the settings on the right, in a basic and an advanced view; the destination at the bottom, where
//! the progress of the export takes its place.
use crate::app::Studio;
use crate::widgets::List;
use crate::icon_data as ic;
use crate::io::{AlphaMode, Chroma, Codec, ExportOptions, Format, Frames, PngLevel, Rate, Speed, Tag};
use crate::model::Project;
use crate::{icons, theme, widgets};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Id, Key, Order, Rect, Response, Rounding, Sense, Stroke, Ui};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

const HEAD: f32 = 52.0;
const FOOT: f32 = 66.0;
/// Width of the settings, their margins aside.
const SIDE: f32 = 376.0;
/// Height of a control, and what separates two lines.
const ROW: f32 = 30.0;
const GAP: f32 = 8.0;
/// Width of the names of the settings.
const NAME: f32 = 104.0;
/// Memory the frames already drawn may take, in bytes.
const KEPT: usize = 192 << 20;

// ---------------------------------------------------------------- preview

#[derive(Clone, Copy, PartialEq)]
enum Hold { Head, First, Last }
/// What the window shows of the film, from its opening to its closing.
struct Film {
    /// The scene as it is exported: without the values only tried on screen.
    scene: Project,
    frame: usize,
    /// Since when it plays, and from which picture of the range.
    play: Option<(f64, usize)>,
    /// Frames drawn, with what they were drawn for.
    kept: HashMap<usize, egui::TextureHandle>,
    made: (u32, bool, bool),
    hold: Option<Hold>,
    /// While exporting: not before this time is another frame drawn.
    rest: f64,
}
impl Film {
    fn new(st: &Studio) -> Self {
        let mut scene = st.project.clone();
        scene.let_go(None);
        Film { scene, frame: st.frame.min(st.project.len().max(1) - 1), play: None, kept: HashMap::new(), made: (0, false, false), hold: None, rest: 0.0 }
    }
    /// Its picture, to be shown over `w` pixels: no sharper than the export will be.
    fn picture(&mut self, ctx: &egui::Context, o: &ExportOptions, w: f32, busy: bool) -> Option<egui::TextureHandle> {
        let k = (w / self.scene.width.max(1) as f32).min(o.scale).min(1.0);
        let made = ((k * 1e5) as u32, o.keeps_alpha(), o.hidden);
        if made != self.made { self.kept.clear(); self.made = made }
        if let Some(t) = self.kept.get(&self.frame) { return Some(t.clone()) }
        let now = ctx.input(|i| i.time);
        if busy && now < self.rest { return None }
        let start = web_time::Instant::now();
        let image = if o.hidden {
            let mut p = self.scene.clone();
            for c in &mut p.columns { c.visible = true }
            crate::render::render_out(&p, self.frame, k, o.keeps_alpha())
        } else { crate::render::render_out(&self.scene, self.frame, k, o.keeps_alpha()) };
        // The export comes first: no more than a fifth of the time goes to showing it.
        self.rest = now + 4.0 * start.elapsed().as_secs_f64();
        if (self.kept.len() + 1) * image.data().len() > KEPT { self.kept.clear() }
        let t = ctx.load_texture("export", crate::render::image(&image), egui::TextureOptions::LINEAR);
        self.kept.insert(self.frame, t.clone());
        Some(t)
    }
}
fn film_id() -> Id { Id::new("export-film") }
type Shared = Arc<Mutex<Film>>;

/// The frame in the middle of `r`, over a checkerboard where it is transparent.
fn picture(ui: &Ui, film: &mut Film, o: &ExportOptions, r: Rect, busy: bool) {
    let size = vec2(film.scene.width.max(1) as f32, film.scene.height.max(1) as f32);
    let pic = Rect::from_center_size(r.center(), size * (r.width() / size.x).min(r.height() / size.y));
    // Its top in line with the settings.
    let pic = pic.translate(vec2(0.0, r.min.y - pic.min.y));
    let last = film_id().with("shown");
    let tex = film.picture(ui.ctx(), o, pic.width() * ui.ctx().pixels_per_point(), busy).or_else(|| ui.data(|d| d.get_temp::<egui::TextureHandle>(last)));
    let Some(tex) = tex else { return };
    if o.keeps_alpha() {
        const S: f32 = 8.0;
        let q = ui.painter_at(pic);
        q.rect_filled(pic, 0.0, Color32::from_gray(0x48));
        for y in 0..(pic.height() / S).ceil() as i32 { for x in (y % 2..(pic.width() / S).ceil() as i32).step_by(2) {
            q.rect_filled(Rect::from_min_size(pic.min + vec2(x as f32 * S, y as f32 * S), vec2(S, S)), 0.0, Color32::from_gray(0x5a));
        } }
    }
    egui::Image::from_texture((tex.id(), pic.size())).rounding(if o.keeps_alpha() { 0.0 } else { 10.0 }).paint_at(ui, pic);
    ui.data_mut(|d| d.insert_temp(last, tex));
}

/// First and last frame of the range, 0-based.
fn ends(o: &ExportOptions, p: &Project) -> (usize, usize) {
    let last = p.len().max(1) - 1;
    match o.frames { Frames::All => (0, last), Frames::Play => p.play_range(), Frames::Custom(a, b) => (a.min(last), b.min(last)) }
}
/// How many frames between two numbers of the ruler, each `cell` points wide.
fn stride(cell: f32, fps: f32) -> usize {
    let f = fps.round().max(2.0) as usize;
    [1, 2, 4, 6].into_iter().filter(|n| *n < f / 2).chain([f / 2, f, 2 * f, 5 * f, 10 * f, 30 * f, 60 * f]).find(|n| *n as f32 * cell >= 44.0).unwrap_or(300 * f)
}
/// The timeline: a graduated line, the range on it between its two ends, and a round knob on the
/// frame shown.
fn ruler(ui: &Ui, film: &mut Film, o: &mut ExportOptions, r: Rect, busy: bool) {
    let n = film.scene.len().max(1);
    let (a, b) = ends(o, &film.scene);
    let cell = r.width() / n as f32;
    let x = |f: f32| r.min.x + f * cell;
    let y = r.min.y + 38.5;
    let resp = ui.interact(r.expand2(vec2(7.0, 0.0)), film_id().with("ruler"), if busy { Sense::hover() } else { Sense::click_and_drag() });
    let knob = x(film.frame as f32 + 0.5);
    // What the pointer would take: an end when it is nearer than the knob, or below the line.
    let at = |q: egui::Pos2| {
        let (da, db) = ((q.x - x(a as f32)).abs(), (q.x - x(b as f32 + 1.0)).abs());
        let near = da.min(db);
        if near < 8.0 && (q.y > y + 3.0 || near < (q.x - knob).abs()) { if da < db { Hold::First } else { Hold::Last } } else { Hold::Head }
    };
    if resp.is_pointer_button_down_on() {
        if let Some(q) = resp.interact_pointer_pos() {
            if film.hold.is_none() { film.hold = Some(at(ui.input(|i| i.pointer.press_origin()).unwrap_or(q))) }
            film.play = None;
            let f = (((q.x - r.min.x) / cell).floor().max(0.0) as usize).min(n - 1);
            film.frame = f;
            match film.hold {
                Some(Hold::First) => { film.frame = f.min(b); if film.frame != a { o.frames = Frames::Custom(film.frame, b) } }
                Some(Hold::Last) => { film.frame = f.max(a); if film.frame != b { o.frames = Frames::Custom(a, film.frame) } }
                _ => {}
            }
        }
    } else { film.hold = None }
    let held = film.hold.or_else(|| resp.hover_pos().map(at)).filter(|_| !busy);
    if matches!(held, Some(Hold::First | Hold::Last)) { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal) }
    // ---- Drawn with where the drag has just put things.
    let (a, b) = ends(o, &film.scene);
    let p = ui.painter();
    let step = stride(cell, film.scene.fps);
    let fine = if cell >= 3.0 { 1 } else { (step / 2).max(1) };
    for f in (0..n).step_by(fine) {
        let within = (a..=b).contains(&f);
        let h = if f % step == 0 { 13.0 } else if step % 2 == 0 && f % (step / 2) == 0 { 8.0 } else { 4.0 };
        let c = if within { theme::empty() } else { theme::outline() };
        p.vline(x(f as f32 + 0.5), y - h..=y, Stroke::new(1.0_f32, c));
        if f % step == 0 {
            let x = x(f as f32 + 0.5).min(r.max.x - 6.0);
            p.text(pos2(x, r.min.y + 14.0), Align2::CENTER_CENTER, f + 1, FontId::proportional(10.5), if within { theme::soft() } else { theme::off() });
        }
    }
    p.hline(r.x_range(), y, Stroke::new(1.0_f32, theme::outline()));
    let (xa, xb) = (x(a as f32), x(b as f32 + 1.0));
    let ink = theme::mix(theme::accent(), theme::strong(), if theme::light() { 0.0 } else { 0.2 });
    p.rect_filled(Rect::from_min_max(pos2(xa, y - 1.0), pos2(xb, y + 1.0)), 1.0, ink);
    for (x, me) in [(xa, Hold::First), (xb, Hold::Last)] {
        let grow = if held == Some(me) { 1.0 } else { 0.0 };
        p.rect_filled(Rect::from_center_size(pos2(x, y), vec2(4.0 + grow, 15.0 + 2.0 * grow)), 2.0, ink);
    }
    let knob = x(film.frame as f32 + 0.5);
    p.vline(knob, y - 17.0..=y, Stroke::new(1.0_f32, theme::strong()));
    p.circle_filled(pos2(knob, y), if held == Some(Hold::Head) { 6.5 } else { 6.0 }, theme::strong());
}
/// The line under the timeline: the range, the buttons that play it, the frame shown.
fn transport(ui: &mut Ui, film: &mut Film, o: &mut ExportOptions, r: Rect, busy: bool) {
    let (a, b) = ends(o, &film.scene);
    let n = film.scene.len().max(1);
    let y = r.center().y;
    ui.add_enabled_ui(!busy, |ui| {
        let kinds = [(1, "Play range", ""), (0, "All frames", ""), (2, "Custom", "")];
        let was = match o.frames { Frames::All => 0, Frames::Play => 1, Frames::Custom(..) => 2 };
        let mut k = was;
        menu(ui, Rect::from_min_size(pos2(r.min.x, y - ROW / 2.0), vec2(116.0, ROW)), "range", &mut k, &kinds);
        if k != was {
            o.frames = match k { 0 => Frames::All, 1 => Frames::Play, _ => Frames::Custom(a, b) };
            let (a, b) = ends(o, &film.scene);
            film.frame = film.frame.clamp(a, b.max(a));
        }
        let (mut x0, mut x1) = (a + 1, b + 1);
        let at = |x: f32| Rect::from_min_size(pos2(r.min.x + x, y - ROW / 2.0), vec2(44.0, ROW));
        if number(ui, at(122.0), egui::DragValue::new(&mut x0).range(1..=b + 1).speed(0.2)).on_hover_text("First frame written").changed() { o.frames = Frames::Custom(x0 - 1, b); film.frame = x0 - 1; film.play = None }
        ui.painter().text(pos2(r.min.x + 173.0, y), Align2::CENTER_CENTER, "–", FontId::proportional(13.0), theme::dim());
        if number(ui, at(180.0), egui::DragValue::new(&mut x1).range(a + 1..=n).speed(0.2)).on_hover_text("Last frame written").changed() { o.frames = Frames::Custom(a, x1 - 1); film.frame = x1 - 1; film.play = None }

        let mid = r.center().x;
        let small = |ui: &Ui, x: f32, tip: &str, back: bool| {
            let q = Rect::from_center_size(pos2(x, y), vec2(30.0, 34.0));
            let resp = ui.interact(q, film_id().with(tip), Sense::click()).on_hover_text(tip);
            let (c, s) = (if resp.hovered() { theme::strong() } else { theme::icon() }, if back { -1.0 } else { 1.0 });
            let o = q.center();
            ui.painter().add(egui::Shape::convex_polygon(vec![o + vec2(-4.0 * s, -4.0), o + vec2(2.0 * s, 0.0), o + vec2(-4.0 * s, 4.0)], c, Stroke::NONE));
            ui.painter().rect_filled(Rect::from_center_size(o + vec2(3.5 * s, 0.0), vec2(1.5, 8.0)), 0.0, c);
            resp.clicked()
        };
        if small(ui, mid - 39.0, "First frame of the range", true) { film.frame = a; film.play = None }
        if small(ui, mid + 39.0, "Last frame of the range", false) { film.frame = b; film.play = None }
        let q = Rect::from_center_size(pos2(mid, y), vec2(40.0, 34.0));
        let resp = ui.interact(q, film_id().with("play"), Sense::click()).on_hover_text("Play  (Space)");
        ui.painter().rect_filled(q, 10.0, if resp.hovered() { theme::hover() } else { theme::widget() });
        let c = q.center();
        if film.play.is_some() {
            for x in [-2.8, 2.8] { ui.painter().rect_filled(Rect::from_center_size(c + vec2(x, 0.0), vec2(3.0, 10.0)), 1.0, theme::strong()); }
        } else { ui.painter().add(egui::Shape::convex_polygon(vec![c + vec2(-3.5, -5.5), c + vec2(5.5, 0.0), c + vec2(-3.5, 5.5)], theme::strong(), Stroke::NONE)); }
        let key = !busy && !ui.ctx().wants_keyboard_input() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Space));
        if resp.clicked() || key {
            film.play = if film.play.is_some() { None } else {
                let list = o.frame_list(&film.scene);
                // From the frame shown, or from the start when it is the last one or out of the range.
                let from = list.iter().position(|f| *f >= film.frame).filter(|i| film.frame >= a && i + 1 < list.len()).unwrap_or(0);
                Some((ui.input(|i| i.time), from))
            };
        }
    });
    let p = ui.painter();
    let end = p.text(pos2(r.max.x, y), Align2::RIGHT_CENTER, format!(" / {n}"), FontId::proportional(13.0), theme::dim());
    p.text(pos2(end.min.x, y), Align2::RIGHT_CENTER, film.frame + 1, FontId::proportional(13.0), theme::strong());
}
/// Playing: the frame to show now, those there was no time for being passed over.
fn play(ctx: &egui::Context, film: &mut Film, o: &ExportOptions) {
    let Some((since, from)) = film.play else { return };
    let list = o.frame_list(&film.scene);
    if list.is_empty() { film.play = None; return }
    let fps = if o.format.sequence() { film.scene.fps } else { o.fps }.max(1.0) as f64;
    let gone = (ctx.input(|i| i.time) - since) * fps;
    film.frame = list[(from + gone.max(0.0) as usize) % list.len()];
    ctx.request_repaint_after(std::time::Duration::from_secs_f64(((1.0 - gone.fract()) / fps).max(0.001)));
}

// ---------------------------------------------------------------- controls

/// A number in a sunken field.
fn number(ui: &mut Ui, r: Rect, v: egui::DragValue) -> Response {
    ui.scope(|ui| {
        let s = ui.visuals_mut();
        for w in [&mut s.widgets.inactive, &mut s.widgets.hovered, &mut s.widgets.active] {
            (w.weak_bg_fill, w.bg_fill, w.rounding, w.bg_stroke) = (well(), well(), Rounding::same(9.0), Stroke::NONE);
        }
        s.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, theme::outline());
        s.widgets.active.bg_stroke = Stroke::new(1.0_f32, theme::accent());
        s.extreme_bg_color = well();
        ui.spacing_mut().interact_size = r.size();
        ui.put(r, v)
    }).inner
}
/// What fields are sunk into: darker than the panel whatever it lies on.
fn well() -> Color32 { if theme::light() { theme::sunk() } else { theme::canvas() } }
/// A choice in a list that opens under it. Value, name, what it does.
fn menu<T: PartialEq + Copy>(ui: &mut Ui, r: Rect, id: &str, v: &mut T, all: &[(T, &str, &str)]) {
    let now = all.iter().find(|x| x.0 == *v).map_or("", |x| x.1);
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Center)));
    c.spacing_mut().interact_size.y = r.height();
    c.spacing_mut().button_padding = vec2(11.0, 4.0);
    let s = c.visuals_mut();
    for w in [&mut s.widgets.inactive, &mut s.widgets.hovered, &mut s.widgets.active, &mut s.widgets.open] { (w.rounding, w.bg_stroke) = (Rounding::same(9.0), Stroke::NONE) }
    s.widgets.active.weak_bg_fill = theme::hover();
    (s.window_fill, s.window_stroke, s.menu_rounding) = (theme::card(), Stroke::new(1.0_f32, theme::outline()), Rounding::same(12.0));
    c.spacing_mut().menu_margin = egui::Margin::same(4.0);
    egui::ComboBox::from_id_salt(("export", id)).width(r.width()).height(320.0).truncate().selected_text(egui::RichText::new(now).size(13.0))
        .icon(|ui, r, w, _, _| {
            let c = r.center();
            ui.painter().add(egui::Shape::line(vec![c + vec2(-4.0, -2.0), c + vec2(0.0, 2.0), c + vec2(4.0, -2.0)], Stroke::new(1.6_f32, w.fg_stroke.color)));
        })
        .show_ui(&mut c, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (to, name, tip) in all {
                let (q, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
                let on = to == v;
                if on || resp.hovered() { ui.painter().rect_filled(q, 8.0, if on { theme::accent() } else { theme::hover() }); }
                ui.painter().text(q.left_center() + vec2(9.0, 0.0), Align2::LEFT_CENTER, name, FontId::proportional(13.0), if on { theme::on_accent() } else { theme::text() });
                let resp = if tip.is_empty() { resp } else { resp.on_hover_text(*tip) };
                if resp.clicked() { *v = *to; ui.memory_mut(|m| m.close_popup()) }
            }
        });
}
/// One choice among a few, side by side over all of `r`.
fn seg<T: PartialEq + Copy>(ui: &Ui, r: Rect, id: &str, v: &mut T, all: &[(T, &str, &str)]) -> bool {
    ui.painter().rect_filled(r, 10.0, well());
    let w = (r.width() - 4.0) / all.len() as f32;
    let mut new = false;
    for (i, (to, name, tip)) in all.iter().enumerate() {
        let q = Rect::from_min_size(pos2(r.min.x + 2.0 + i as f32 * w, r.min.y + 2.0), vec2(w, r.height() - 4.0));
        let resp = ui.interact(q, ui.id().with(("export-seg", id, i)), Sense::click());
        let on = to == v;
        if on { ui.painter().rect_filled(q, 8.0, theme::accent()); }
        ui.painter().text(q.center(), Align2::CENTER_CENTER, name, FontId::proportional(13.0), if on { theme::on_accent() } else if resp.hovered() { theme::strong() } else { theme::soft() });
        let resp = if tip.is_empty() { resp } else { resp.on_hover_text(*tip) };
        if resp.clicked() && !on { *v = *to; new = true }
    }
    new
}
/// A button of the bar at the bottom.
fn button(ui: &Ui, r: Rect, text: &str, main: bool, on: bool) -> bool {
    let resp = ui.interact(r, ui.id().with(("export-button", text)), if on { Sense::click() } else { Sense::hover() });
    let hot = on && resp.hovered();
    let fill = match (main && on, hot) { (true, true) => theme::accent_hot(), (true, _) => theme::accent(), (_, true) => theme::hover(), _ => theme::widget() };
    ui.painter().rect_filled(r, 10.0, fill);
    ui.painter().text(r.center(), Align2::CENTER_CENTER, text, FontId::proportional(13.0), if !on { theme::dim() } else if main { theme::on_accent() } else { theme::text() });
    resp.clicked()
}
/// One setting: its name, then the place of its control.
fn row(ui: &mut Ui, name: &str, tip: &str, f: impl FnOnce(&mut Ui, Rect)) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let label = Rect::from_min_size(r.min, vec2(NAME, ROW));
    ui.painter().text(label.left_center(), Align2::LEFT_CENTER, name, FontId::proportional(13.0), theme::soft());
    if !tip.is_empty() { ui.interact(label, ui.id().with(("export-name", name)), Sense::hover()).on_hover_text(tip); }
    // On its own, so that what is put there does not push the next line down.
    f(&mut ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt(name)), Rect::from_min_max(pos2(r.min.x + NAME, r.min.y), r.max));
}
/// A whole number on the fine line, and in a field. `flip` when lower is better: better is always
/// at the right.
fn slide(ui: &mut Ui, r: Rect, v: &mut u32, (lo, hi): (u32, u32), flip: bool) {
    let field = Rect::from_min_max(pos2(r.max.x - 48.0, r.min.y), r.max);
    let line = Rect::from_min_max(pos2(r.min.x, r.center().y - 7.5), pos2(field.min.x - 6.0, r.center().y + 7.5));
    let turn = |x: f32| if flip { (lo + hi) as f32 - x } else { x };
    let mut f = turn(*v as f32);
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(line).id_salt("slide"));
    if widgets::track(&mut c, &mut f, &(lo as f32..=hi as f32), false).changed() { *v = turn(f).round() as u32 }
    number(ui, field, egui::DragValue::new(v).range(lo..=hi).speed(0.1));
}
fn tick(ui: &mut Ui, r: Rect, on: bool, v: &mut bool, text: &str, why: &str) {
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Center)));
    c.add_enabled(on, widgets::Check::new(v, egui::RichText::new(text).size(13.0))).on_disabled_hover_text(why);
}

// ---------------------------------------------------------------- settings

/// The scale that gives `px` pixels: just over it, since the size is cut to a whole number.
fn size_scale(px: u32, of: u32) -> f32 { if px == of { 1.0 } else { ((px as f32 + 0.02) / of.max(1) as f32).clamp(0.005, 480.0) } }
fn output(ui: &mut Ui, p: &Project, o: &mut ExportOptions) {
    row(ui, "Format", o.format.hint(), |ui, r| {
        const ORDER: [Format; 7] = [Format::Mp4, Format::Mov, Format::WebM, Format::Gif, Format::PngSequence, Format::JpegSequence, Format::TiffSequence];
        let was = o.format;
        menu(ui, r, "format", &mut o.format, &ORDER.map(|f| (f, f.name(), f.hint())));
        if o.format != was && !o.path.as_os_str().is_empty() { o.path.set_extension(o.format.ext()); }
    });
    row(ui, "Size", "In pixels. The proportions are those of the scene.", |ui, r| {
        let (w, h) = o.size(p);
        let each = (r.width() - 42.0) / 2.0;
        let field = |x: f32| Rect::from_min_size(pos2(r.min.x + x, r.min.y), vec2(each, ROW));
        let (mut a, mut b) = (w, h);
        if number(ui, field(0.0), egui::DragValue::new(&mut a).range(16..=7680)).changed() { o.scale = size_scale(a, p.width) }
        ui.painter().text(pos2(r.min.x + each + 9.0, r.center().y), Align2::CENTER_CENTER, "×", FontId::proportional(13.0), theme::dim());
        if number(ui, field(each + 18.0), egui::DragValue::new(&mut b).range(16..=7680)).changed() { o.scale = size_scale(b, p.height) }
        ui.painter().text(r.right_center(), Align2::RIGHT_CENTER, "px", FontId::proportional(13.0), theme::dim());
    });
    row(ui, "Scale", "Against the size of the scene", |ui, r| {
        let mut k = (o.scale * 1000.0).round() as u32;
        let was = k;
        let own = format!("{} %", k as f32 / 10.0);
        let mut all = vec![(250, "25 %", ""), (500, "50 %", ""), (1000, "100 %", ""), (2000, "200 %", "")];
        if !all.iter().any(|x| x.0 == k) { all.push((k, &own, "")) }
        menu(ui, Rect::from_min_size(r.min, vec2(104.0, ROW)), "scale", &mut k, &all);
        if k != was { o.scale = k as f32 / 1000.0 }
    });
    if !o.format.sequence() {
        row(ui, "Frame rate", "Frames per second", |ui, r| {
            number(ui, Rect::from_min_size(r.min, vec2(48.0, ROW)), egui::DragValue::new(&mut o.fps).range(1.0..=120.0).speed(0.1).custom_formatter(|v, _| format!("{}", (v * 1000.0).round() / 1000.0)));
            let mut f = (o.fps * 1000.0).round() as u32;
            if seg(ui, Rect::from_min_max(pos2(r.min.x + 54.0, r.min.y), r.max), "fps", &mut f, &[(12000, "12", ""), (24000, "24", ""), (25000, "25", ""), (30000, "30", ""), (60000, "60", "")]) { o.fps = f as f32 / 1000.0 }
        });
    }
    if o.format.video() {
        row(ui, "Sound", "", |ui, r| {
            let any = p.sounds.iter().any(|s| !s.muted);
            let left = any && o.audio && !o.sound(p);
            tick(ui, r, any, &mut o.audio, if left { "Left out: the frames are retimed" } else { "Include the scene's sound" }, "The scene has no sound");
        });
    }
    if o.format.alpha() { row(ui, "Background", "", |ui, r| tick(ui, r, true, &mut o.transparent, "Transparent", "")); }
}
fn encoding(ui: &mut Ui, p: &Project, o: &mut ExportOptions) {
    match o.format {
        Format::Mp4 => {
            row(ui, "Codec", "", |ui, r| { seg(ui, r, "codec", &mut o.codec, &[(Codec::H264, "H.264", "libx264: plays everywhere"), (Codec::H265, "H.265", "HEVC, libx265: smaller files, fewer players")]); });
            row(ui, "Rate control", "", |ui, r| { seg(ui, r, "rate", &mut o.rate, &[(Rate::Crf, "Quality", "The same quality all along (CRF)"), (Rate::Bitrate, "Bitrate", "An average target: a file size known in advance")]); });
            match o.rate {
                Rate::Crf => row(ui, "CRF", "0 lossless, 18 visually lossless, 23 default, 28 small", |ui, r| slide(ui, r, &mut o.crf, (0, 51), true)),
                Rate::Bitrate => row(ui, "Bitrate", "In megabits per second", |ui, r| {
                    number(ui, Rect::from_min_size(r.min, vec2(92.0, ROW)), egui::DragValue::new(&mut o.mbps).range(0.1..=400.0).speed(0.1).suffix(" Mb/s"));
                }),
            }
            row(ui, "Preset", "Slower: smaller files, same quality", |ui, r| menu(ui, r, "preset", &mut o.speed, &Speed::ALL.map(|s| (s, s.x264(), ""))));
            row(ui, "Pixel format", "", |ui, r| { seg(ui, r, "chroma", &mut o.chroma, &[(Chroma::Yuv420, "yuv420p", "Plays everywhere: phones, browsers, social sites"), (Chroma::Yuv444, "yuv444p", "Sharp coloured lines. Some players and sites refuse it")]); });
            if o.sound(p) { row(ui, "Audio", "AAC", |ui, r| menu(ui, r, "audio", &mut o.audio_kbps, &[(128, "128 kb/s", ""), (192, "192 kb/s", ""), (256, "256 kb/s", ""), (320, "320 kb/s", "")])); }
        }
        Format::WebM => row(ui, "CRF", "VP9: lower is better and larger", |ui, r| slide(ui, r, &mut o.crf, (0, 63), true)),
        Format::Mov => row(ui, "Profile", "4444 when the background is transparent", |ui, r| { ui.painter().text(r.left_center(), Align2::LEFT_CENTER, format!("ProRes {}, 10 bits", if o.keeps_alpha() { "4444" } else { "422 HQ" }), FontId::proportional(13.0), theme::text()); }),
        Format::Gif => {
            row(ui, "Playback", "", |ui, r| { seg(ui, r, "loop", &mut o.gif_loop, &[(true, "Loop forever", ""), (false, "Play once", "")]); });
            row(ui, "Colours", "How long is spent choosing the 256 colours", |ui, r| { seg(ui, r, "colours", &mut o.gif_speed, &[(1, "Best", ""), (10, "Balanced", ""), (30, "Fast", "")]); });
        }
        Format::PngSequence => row(ui, "Compression", "Lossless in every case", |ui, r| { seg(ui, r, "png", &mut o.png, &[(PngLevel::Fast, "Fast", ""), (PngLevel::Default, "Balanced", ""), (PngLevel::Best, "Smallest", "")]); }),
        Format::TiffSequence => row(ui, "Compression", "Lossless in every case", |ui, r| { seg(ui, r, "tiff", &mut o.tiff_deflate, &[(true, "Deflate", ""), (false, "None", "")]); }),
        Format::JpegSequence => row(ui, "Quality", "", |ui, r| slide(ui, r, &mut o.jpeg_quality, (1, 100), false)),
    }
}
fn image(ui: &mut Ui, p: &Project, o: &mut ExportOptions) {
    row(ui, "Antialiasing", "Smoother lines and grain, at 4 or 16 times the work", |ui, r| { seg(ui, r, "samples", &mut o.samples, &[(1, "Standard", ""), (2, "2×", ""), (4, "4×", "")]); });
    row(ui, "Colour tag", "The colour space written into PNG and video files. The pixels stay as rendered.", |ui, r| {
        let tip = |t: Tag| match t { Tag::Project => p.profile.hint(), Tag::Untagged => "Programs then assume sRGB", _ => "" };
        menu(ui, r, "tag", &mut o.tag, &Tag::ALL.map(|t| (t, t.name(), tip(t))));
    });
    row(ui, "Layers", "", |ui, r| tick(ui, r, true, &mut o.hidden, "Include hidden layers", ""));
    if o.keeps_alpha() && matches!(o.format, Format::PngSequence | Format::TiffSequence) {
        row(ui, "Alpha", "", |ui, r| { seg(ui, r, "alpha", &mut o.alpha, &[(AlphaMode::Straight, "Straight", "What nearly every program expects"), (AlphaMode::Premultiplied, "Premultiplied", "For some compositors")]); });
    }
}
fn files(ui: &mut Ui, o: &mut ExportOptions) {
    row(ui, "Frame step", "Write one frame out of so many. To keep the timing of a video, divide its rate by the step.", |ui, r| {
        number(ui, Rect::from_min_size(r.min, vec2(48.0, ROW)), egui::DragValue::new(&mut o.step).range(1..=100).speed(0.05));
        let t = match o.step { 1 => "Every frame".into(), n @ 2..=4 => format!("On {n}s"), n => format!("One frame out of {n}") };
        ui.painter().text(pos2(r.min.x + 56.0, r.center().y), Align2::LEFT_CENTER, t, FontId::proportional(13.0), theme::dim());
    });
    row(ui, "Existing files", "", |ui, r| { seg(ui, r, "existing", &mut o.overwrite, &[(true, "Replace", ""), (false, "Stop", "Nothing is written over")]); });
    if !o.format.sequence() { return }
    row(ui, "File names", "", |ui, r| {
        const ALL: [(&str, &str, &str); 4] = [(".", "name.0001", ""), ("_", "name_0001", ""), ("-", "name-0001", ""), ("", "name0001", "")];
        let mut s = ALL.iter().find(|x| x.0 == o.sep).map_or(".", |x| x.0);
        menu(ui, r, "names", &mut s, &ALL);
        if s != o.sep { o.sep = s.into() }
    });
    row(ui, "Digits", "", |ui, r| { let mut d = o.digits as u32; slide(ui, r, &mut d, (1, 9), false); o.digits = d as usize });
    row(ui, "Numbering", "", |ui, r| { seg(ui, r, "numbers", &mut o.frame_numbers, &[(true, "Frame number", ""), (false, "From 1", "")]); });
    row(ui, "Per layer", "Each visible layer gets its own files, named after it, rendered alone with the camera and effects", |ui, r| tick(ui, r, true, &mut o.per_layer, "One sequence per layer", ""));
}
/// How it is encoded, in a few words.
fn coded(o: &ExportOptions) -> String {
    match o.format {
        Format::Mp4 => format!("{}, {}", if o.codec == Codec::H264 { "H.264" } else { "H.265" }, if o.rate == Rate::Crf { format!("CRF {}", o.crf) } else { format!("{} Mb/s", o.mbps) }),
        Format::Mov => if o.keeps_alpha() { "ProRes 4444".into() } else { "ProRes 422 HQ".into() },
        Format::WebM => format!("VP9, CRF {}", o.crf),
        Format::Gif => if o.gif_loop { "Loop forever".into() } else { "Play once".into() },
        Format::PngSequence => match o.png { PngLevel::Fast => "Fast", PngLevel::Default => "Balanced", PngLevel::Best => "Smallest" }.into(),
        Format::TiffSequence => if o.tiff_deflate { "Deflate".into() } else { "None".into() },
        Format::JpegSequence => format!("Quality {}", o.jpeg_quality),
    }
}
/// A group of settings that opens and closes, on a ground hardly lighter than the window. Closed, it
/// tells its main setting.
fn drawer(ui: &mut Ui, name: &str, brief: &str, f: impl FnOnce(&mut Ui)) {
    let id = Id::new(("export-drawer", name));
    let mut open: bool = ui.data(|d| d.get_temp(id)).unwrap_or(true);
    let ground = theme::mix(theme::panel(), if theme::light() { Color32::WHITE } else { theme::strong() }, if theme::light() { 0.55 } else { 0.033 });
    egui::Frame::none().fill(ground).rounding(11.0).inner_margin(egui::Margin::symmetric(12.0, 0.0)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
        if resp.clicked() { open = !open; ui.data_mut(|d| d.insert_temp(id, open)) }
        let t = ui.ctx().animate_bool_with_time_and_easing(id.with("reveal"), open, 0.22, egui::emath::easing::quadratic_in_out);
        let turn = egui::emath::Rot2::from_angle(t * std::f32::consts::FRAC_PI_2);
        let c = pos2(r.min.x + 5.0, r.center().y);
        let p = ui.painter();
        p.add(egui::Shape::line([(-2.0, -4.0), (2.0, 0.0), (-2.0, 4.0)].map(|(x, y)| c + turn * vec2(x, y)).to_vec(), Stroke::new(1.6_f32, if resp.hovered() { theme::strong() } else { theme::dim() })));
        p.text(pos2(r.min.x + 18.0, c.y), Align2::LEFT_CENTER, name, FontId::proportional(13.0), theme::strong());
        p.text(r.right_center(), Align2::RIGHT_CENTER, brief, FontId::proportional(12.0), theme::dim().gamma_multiply(1.0 - t));
        widgets::reveal(ui, id, open, |ui| {
            ui.spacing_mut().item_spacing.y = GAP;
            f(ui);
            ui.add_space(12.0 - GAP);
        });
    });
}
fn settings(ui: &mut Ui, p: &Project, o: &mut ExportOptions, r: Rect) {
    let facts = Rect::from_min_max(pos2(r.min.x, r.max.y - 56.0), r.max);
    let list = Rect::from_min_max(r.min, pos2(r.max.x, facts.min.y - 14.0));
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(list), |ui| {
        egui::ScrollArea::vertical().id_salt(("export-list", o.advanced)).max_height(list.height()).auto_shrink([false, false]).show_list(ui, |ui| {
            // The bar has its own place at the right.
            ui.set_max_width(list.width() - if o.advanced { 10.0 } else { 0.0 });
            if !o.advanced { ui.spacing_mut().item_spacing.y = GAP; output(ui, p, o); return }
            ui.spacing_mut().item_spacing.y = 6.0;
            let (w, h) = o.size(p);
            drawer(ui, "Output", &format!("{}, {w} × {h}", o.format.ext().to_uppercase()), |ui| output(ui, p, o));
            drawer(ui, "Encoding", &coded(o), |ui| encoding(ui, p, o));
            drawer(ui, "Image", match o.samples { 1 => "Standard", 2 => "2×", _ => "4×" }, |ui| image(ui, p, o));
            drawer(ui, "Files", if o.overwrite { "Replace" } else { "Stop" }, |ui| files(ui, o));
        });
    });
    let q = ui.painter_at(facts);
    q.hline(facts.x_range(), facts.min.y + 0.5, Stroke::new(1.0_f32, theme::rule()));
    if let Some(e) = o.problem(p) {
        let g = q.layout(e, FontId::proportional(12.5), theme::select(), facts.width());
        q.galley(pos2(facts.min.x, facts.center().y - g.size().y / 2.0), g, theme::select());
        return;
    }
    let n = o.targets_count(p);
    let time = o.frame_list(p).len() as f32 / o.fps.max(1.0);
    let about = if o.format == Format::Mp4 && o.rate == Rate::Bitrate { format!(", about {:.1} MB", o.mbps * time / 8.0) } else { String::new() };
    let first = o.targets(p).first().and_then(|f| f.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
    let all = if o.format.sequence() { [("Files", n.to_string()), ("First file", first), ("Encoding", coded(o))] } else { [("Frames", n.to_string()), ("Duration", format!("{time:.1} s")), ("Encoding", coded(o) + &about)] };
    let mut x = facts.min.x;
    for (name, value) in all {
        let a = q.text(pos2(x, facts.min.y + 20.0), Align2::LEFT_CENTER, name, FontId::proportional(11.5), theme::dim());
        let b = q.text(pos2(x, facts.min.y + 38.0), Align2::LEFT_CENTER, value, FontId::proportional(13.0), theme::text());
        x = a.max.x.max(b.max.x) + 28.0;
    }
}

// ---------------------------------------------------------------- window

#[derive(Clone, Copy, PartialEq)]
enum Hit { Export, Save, Close, Back, Cancel, Folder }

pub fn window(ctx: &egui::Context, st: &mut Studio) {
    // What is shown: settings being made, those of the export running, or of the one that has ended.
    let done = st.job.as_ref().map(|j| (j.done.load(Ordering::Relaxed), j.total));
    if let Some(r) = st.job.as_ref().and_then(|j| j.result.lock().ok().and_then(|mut r| r.take())) {
        st.job = None;
        st.status = match &r { Ok(s) => s.clone(), Err(e) => format!("Export failed: {e}") };
        st.exported = Some(r);
    }
    if st.export.is_some() { st.exported = None }
    let busy = st.job.is_some();
    let shut = busy || st.exported.is_some();
    let Some(mut o) = st.export.take().or_else(|| st.last_export.clone().filter(|_| shut)) else {
        // Closed: the frames drawn are let go.
        if ctx.data(|d| d.get_temp::<Shared>(film_id())).is_some() { ctx.data_mut(|d| { d.remove::<Shared>(film_id()); d.remove::<egui::TextureHandle>(film_id().with("shown")) }) }
        return;
    };
    let film: Shared = ctx.data(|d| d.get_temp(film_id())).unwrap_or_else(|| {
        let f = Arc::new(Mutex::new(Film::new(st)));
        ctx.data_mut(|d| d.insert_temp(film_id(), f.clone()));
        f
    });
    let mut film = film.lock().unwrap_or_else(|e| e.into_inner());
    if let (true, Some((n, _))) = (busy, done) {
        let list = o.frame_list(&film.scene);
        if !list.is_empty() { film.frame = list[n.saturating_sub(1) % list.len()] }
        film.play = None;
        ctx.request_repaint_after(std::time::Duration::from_millis(60));
    }
    play(ctx, &mut film, &o);
    let p = &st.project;
    let mut hit = None;
    let screen = ctx.screen_rect();
    // The rest of the app waits behind a dim backdrop, as for the other dialogs.
    egui::Area::new(Id::new("export-backdrop")).order(Order::Foreground).fixed_pos(screen.min).movable(false).show(ctx, |ui| {
        let (r, _) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
        ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(90));
    });
    let room = screen.size() - vec2(20.0, 20.0);
    let size = vec2(1040.0, 566.0).min(room);
    let frame = egui::Frame::none().fill(theme::panel()).stroke(Stroke::new(1.0_f32, theme::outline())).rounding(16.0);
    widgets::by_top(ctx, Id::new("export-window"), Some(HEAD));
    egui::Window::new("Export").id(Id::new("export-window")).title_bar(false).frame(frame)
        .order(Order::Foreground).collapsible(false).resizable(true)
        .default_size(size).min_size(vec2(820.0, 460.0).min(room)).max_size(room)
        .pivot(Align2::CENTER_CENTER).default_pos(screen.center()).constrain(true)
        .show(ctx, |ui| {
            // Under the lists it opens.
            if !ctx.memory(|m| m.any_popup_open()) { ctx.move_to_top(ui.layer_id()) }
            let (all, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
            // ---- Top.
            let y = all.min.y + HEAD / 2.0;
            ui.painter().text(pos2(all.min.x + 20.0, y), Align2::LEFT_CENTER, "Export", FontId::proportional(17.0), theme::strong());
            if !busy {
                let x = Rect::from_center_size(pos2(all.max.x - 29.0, y), vec2(34.0, 34.0));
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(x).layout(egui::Layout::centered_and_justified(egui::Direction::TopDown)), |ui| if icons::btn(ui, &ic::X, "Close  (Escape)").clicked() { hit = Some(Hit::Close) });
            }
            if !shut {
                seg(ui, Rect::from_min_size(pos2(all.max.x - 54.0 - 190.0, y - 16.0), vec2(190.0, 32.0)), "view", &mut o.advanced, &[(false, "Basic", "The essentials"), (true, "Advanced", "Every setting")]);
            }
            // ---- The film.
            let foot = Rect::from_min_max(pos2(all.min.x, all.max.y - FOOT), all.max);
            let left = Rect::from_min_max(pos2(all.min.x + 20.0, all.min.y + HEAD), pos2(all.max.x - 20.0 - SIDE - 24.0, foot.min.y));
            let bar = Rect::from_min_max(pos2(left.min.x, left.max.y - 56.0), left.max);
            let time = Rect::from_min_max(pos2(left.min.x, bar.min.y - 54.0), pos2(left.max.x, bar.min.y));
            ruler(ui, &mut film, &mut o, time, shut);
            transport(ui, &mut film, &mut o, bar, shut);
            picture(ui, &mut film, &o, Rect::from_min_max(left.min, pos2(left.max.x, time.min.y)), busy);
            // ---- The settings.
            let side = Rect::from_min_max(pos2(all.max.x - 20.0 - SIDE, left.min.y), pos2(all.max.x - 20.0, foot.min.y));
            ui.scope(|ui| {
                if shut { ui.disable() }
                settings(ui, p, &mut o, side);
            });
            // ---- The bottom.
            let ground = if theme::light() { theme::mix(theme::panel(), Color32::WHITE, 0.55) } else { theme::mix(theme::panel(), theme::canvas(), 0.7) };
            ui.painter().rect_filled(foot.shrink2(vec2(0.5, 0.0)), Rounding { nw: 0.0, ne: 0.0, sw: 15.0, se: 15.0 }, ground);
            let y = foot.center().y;
            let mut right = foot.max.x - 20.0;
            let mut put = |w: f32| { let r = Rect::from_min_max(pos2(right - w, y - 18.0), pos2(right, y + 18.0)); right -= w + 8.0; r };
            let text = |ui: &Ui, t: String, c: Color32| ui.painter().text(pos2(foot.min.x + 20.0, y), Align2::LEFT_CENTER, t, FontId::proportional(13.0), c);
            if let (true, Some((n, total))) = (busy, done) {
                let t = (n as f32 / total.max(1) as f32).min(1.0);
                let line = Rect::from_min_size(foot.min, vec2(foot.width(), 3.0));
                ui.painter().rect_filled(line, 0.0, well());
                ui.painter().rect_filled(Rect::from_min_size(line.min, vec2(line.width() * t, 3.0)), 0.0, theme::accent());
                text(ui, format!("Exporting {} of {total}", (n + 1).min(total)), theme::text());
                if button(ui, put(90.0), "Cancel", false, true) { hit = Some(Hit::Cancel) }
            } else if let Some(r) = &st.exported {
                if r.is_ok() && button(ui, put(120.0), "Open folder", true, true) { hit = Some(Hit::Folder) }
                if button(ui, put(138.0), "Back to settings", false, true) { hit = Some(Hit::Back) }
                match r {
                    Ok(_) => text(ui, { let n = o.targets_count(p); format!("{n} {}{} exported", if o.format.sequence() { "file" } else { "frame" }, if n == 1 { "" } else { "s" }) }, theme::text()),
                    Err(e) => text(&ui.new_child(egui::UiBuilder::new().max_rect(foot)), format!("Export failed: {e}"), theme::select()),
                };
            } else {
                let ok = o.problem(p).is_none();
                if button(ui, put(110.0), "Export", true, ok) { hit = Some(Hit::Export) }
                if button(ui, put(134.0), "Save and export", false, ok) { hit = Some(Hit::Save) }
                let name = text(ui, "Save to".into(), theme::soft());
                let browse = Rect::from_min_size(pos2((name.max.x + 14.0 + 440.0).min(right - 90.0 - 12.0) + 8.0, y - 18.0), vec2(86.0, 36.0));
                let field = Rect::from_min_max(pos2(name.max.x + 14.0, y - 18.0), pos2(browse.min.x - 8.0, y + 18.0));
                let deep = if theme::light() { theme::sunk() } else { theme::mix(theme::canvas(), Color32::BLACK, 0.3) };
                ui.painter().rect_filled(field, 10.0, deep);
                let mut t = o.path.display().to_string();
                let edit = egui::TextEdit::singleline(&mut t).frame(false).font(FontId::proportional(13.0)).vertical_align(egui::Align::Center).margin(egui::Margin::symmetric(12.0, 0.0));
                if ui.put(field, edit).changed() { o.path = t.into() }
                if button(ui, browse, "Browse…", false, true) {
                    let mut d = crate::web::FileDialog::new().add_filter(o.format.name(), &[o.format.ext()]);
                    if let Some(dir) = o.path.parent().filter(|d| d.is_dir()) { d = d.set_directory(dir) }
                    let name = o.path.file_name().map_or_else(|| format!("{}.{}", p.name, o.format.ext()), |n| n.to_string_lossy().into_owned());
                    if let Some(f) = d.set_file_name(name).save_file() { o.path = f }
                }
            }
        });
    drop(film);
    // Escape closes a list that is open before the window.
    if !busy && !ctx.memory(|m| m.any_popup_open()) && ctx.input(|i| i.key_pressed(Key::Escape)) { hit = Some(Hit::Close) }
    // The scene first. Not saved after all (no file chosen, or an error): the window stays.
    if hit == Some(Hit::Save) { hit = if st.save(false) { Some(Hit::Export) } else { None } }
    match hit {
        Some(Hit::Export) => {
            st.last_export = Some(o.clone());
            // Values only tried on screen, without a key, are not in the film.
            let mut p = st.project.clone();
            p.let_go(None);
            st.job = Some(crate::io::export(p, o));
        }
        Some(Hit::Cancel) => {
            if let Some(j) = st.job.take() { j.cancel.store(true, Ordering::Relaxed) }
            st.status = "Export cancelled".into();
            st.export = Some(o);
        }
        Some(Hit::Close) => { st.exported = None; st.last_export = Some(o) }
        Some(Hit::Back) => { st.exported = None; st.export = Some(o) }
        Some(Hit::Folder) => if let Some(d) = o.path.parent() { crate::addons::show_folder(d) },
        _ => if !shut { st.export = Some(o) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numbers_of_the_ruler_never_touch() {
        for fps in [6.0, 12.0, 24.0, 25.0, 29.97, 60.0] { for n in [1usize, 5, 91, 500, 5000, 100_000] {
            let cell = 600.0 / n as f32;
            let s = stride(cell, fps);
            assert!(s >= 1 && (s as f32 * cell >= 44.0 || s >= 60 * fps as usize), "{fps} fps, {n} frames: every {s}");
        } }
        assert_eq!(stride(600.0 / 91.0, 24.0), 12);
    }
    #[test]
    fn the_range_is_dragged_and_played() {
        let (ctx, mut st) = (egui::Context::default(), Studio::new());
        let mut now = 0.0;
        let mut frame = |st: &mut Studio, events: Vec<egui::Event>| {
            now += 0.05;
            let _ = ctx.run(egui::RawInput { time: Some(now), events, screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 900.0))), ..Default::default() }, |ctx| window(ctx, st));
        };
        while st.project.len() < 40 { let c = &mut st.project.columns[0]; let v = c.cells.last().cloned().unwrap_or_default(); c.cells.push(v) }
        st.ask_export();
        st.export.as_mut().unwrap().frames = Frames::All;
        for _ in 0..4 { frame(&mut st, vec![]) }
        let n = st.project.len();
        let all = ctx.memory(|m| m.area_rect(Id::new("export-window"))).unwrap();
        let (x0, w, y) = (all.min.x + 20.0, all.width() - 440.0, all.max.y - FOOT - 56.0 - 54.0 + 38.5);
        let x = |f: f32| x0 + f / n as f32 * w;
        let mut drag = |st: &mut Studio, a: egui::Pos2, b: egui::Pos2| {
            let press = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for e in [egui::Event::PointerMoved(a), press(a, true), egui::Event::PointerMoved(a.lerp(b, 0.5)), egui::Event::PointerMoved(b), press(b, false)] { frame(st, vec![e]) }
            frame(st, vec![]);
        };
        drag(&mut st, pos2(x(0.0), y + 6.0), pos2(x(10.5), y + 6.0));
        assert!(st.export.as_ref().unwrap().frames == Frames::Custom(10, n - 1), "{:?}", st.export.as_ref().unwrap().frames);
        drag(&mut st, pos2(x(n as f32), y + 6.0), pos2(x(20.5), y + 6.0));
        assert!(st.export.as_ref().unwrap().frames == Frames::Custom(10, 20), "{:?}", st.export.as_ref().unwrap().frames);
        // The knob goes anywhere, and leaves the range as it is.
        drag(&mut st, pos2(x(20.5), y - 4.0), pos2(x(15.5), y - 4.0));
        let film: Shared = ctx.data(|d| d.get_temp(film_id())).unwrap();
        assert!(film.lock().unwrap().frame == 15 && st.export.as_ref().unwrap().frames == Frames::Custom(10, 20));
        // Playing stays in the range, and stops with the same key.
        let space = || vec![egui::Event::Key { key: Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
        frame(&mut st, space());
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..30 { frame(&mut st, vec![]); seen.insert(film.lock().unwrap().frame); }
        assert!(seen.len() > 5 && seen.iter().all(|f| (10..=20).contains(f)), "{seen:?}");
        frame(&mut st, space());
        assert!(film.lock().unwrap().play.is_none());
        frame(&mut st, vec![egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        frame(&mut st, vec![]);
        assert!(st.export.is_none() && ctx.data(|d| d.get_temp::<Shared>(film_id())).is_none(), "closed, and its frames let go");
    }
    #[test]
    fn every_size_asked_for_is_the_one_written() {
        let mut p = Studio::new().project;
        (p.width, p.height) = (1920, 1080);
        for w in (16..=7680).step_by(7) {
            let o = ExportOptions { scale: size_scale(w, p.width), ..ExportOptions::new(&p) };
            assert_eq!(o.size(&p).0, w);
            let pm = (p.width as f32 * o.scale) as u32;
            assert_eq!(pm, w);
        }
    }
}

//! The reference image of the Color panel: a picture to take colours from, in the panel or in a
//! window of its own.
use crate::app::Studio;
use crate::icon_data as ic;
use crate::{icons, theme};
use eframe::egui::{self, pos2, vec2, Align2, Color32, ColorImage, FontId, Pos2, Rect, Response, Sense, Stroke, TextureHandle, Ui, Vec2};

/// Larger pictures are reduced to this many pixels a side.
const MOST: u32 = 4096;

pub struct Picture { name: String, img: ColorImage, tex: Option<TextureHandle>,
    /// In the window: enlargement over the whole picture shown, and how far it is moved.
    zoom: f32, pan: Vec2 }
#[derive(Default)]
pub struct Reference { picture: Option<Picture>, pub window: bool }

impl Reference {
    pub fn set(&mut self, name: String, p: &tiny_skia::Pixmap) {
        let k = MOST as f32 / p.width().max(p.height()) as f32;
        let small = (k < 1.0).then(|| {
            let mut s = crate::node_fx::blank(((p.width() as f32 * k) as u32).max(1), ((p.height() as f32 * k) as u32).max(1));
            let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
            s.draw_pixmap(0, 0, p.as_ref(), &paint, tiny_skia::Transform::from_scale(k, k), None);
            s
        });
        self.picture = Some(Picture { name, img: crate::render::image(small.as_ref().unwrap_or(p)), tex: None, zoom: 1.0, pan: Vec2::ZERO });
    }
}

fn load(st: &mut Studio) {
    crate::web::pick(st, &[("Images", &crate::media::IMAGES)], false, |st, l| for f in l {
        match crate::media::image(&f) {
            Ok(p) => st.pal.reference.set(f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), &p),
            Err(e) => st.status = format!("{}: {e}", f.display()),
        }
    });
}

/// The section of the Color panel: a place to put a picture, then the picture itself.
pub fn section(ui: &mut Ui, st: &mut Studio) {
    let mut r = std::mem::take(&mut st.pal.reference);
    let (mut new, mut close, mut picked) = (false, false, None);
    if let Some(p) = &mut r.picture {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let w = ui.available_width() - 90.0;
            ui.allocate_ui_with_layout(vec2(w.max(20.0), 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_width(w.max(20.0));
                ui.add(egui::Label::new(egui::RichText::new(&p.name).size(12.0).color(theme::soft())).truncate());
            });
            if icons::btn(ui, &ic::FULLSCREEN_ENTER, "Open in a window").clicked() { r.window = true }
            if icons::btn(ui, &ic::FILE_FOLDER, "Choose another picture").clicked() { new = true }
            if icons::btn(ui, &ic::X, "Remove").clicked() { close = true }
        });
        let w = ui.available_width();
        let h = (w * p.img.size[1] as f32 / p.img.size[0].max(1) as f32).clamp(24.0, 220.0);
        picked = view(ui, p, vec2(w, h), false).1;
    } else {
        let (q, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 84.0), Sense::click());
        let hot = resp.hovered();
        let c = if hot { Color32::WHITE } else { theme::soft() };
        let p = ui.painter_at(q.expand(1.0));
        p.rect_filled(q, 10.0, if hot { theme::widget() } else { theme::sunk() });
        let b = q.shrink(5.0);
        for s in [[b.left_top(), b.right_top()], [b.right_top(), b.right_bottom()], [b.right_bottom(), b.left_bottom()], [b.left_bottom(), b.left_top()]] {
            p.extend(egui::Shape::dashed_line(&s, Stroke::new(1.0_f32, if hot { theme::soft() } else { theme::empty() }), 5.0, 4.0));
        }
        icons::paint(&p, q.center() - vec2(0.0, 18.0), 20.0, &ic::FILE_IMAGE, c);
        p.text(q.center() + vec2(0.0, 6.0), Align2::CENTER_CENTER, "Add a reference picture", FontId::proportional(12.5), c);
        p.text(q.center() + vec2(0.0, 23.0), Align2::CENTER_CENTER, "then pick its colors", FontId::proportional(11.0), theme::dim());
        new = resp.on_hover_text("PNG, JPEG or TIFF").clicked();
    }
    if close { r = Reference::default() }
    st.pal.reference = r;
    if let Some(c) = picked { st.set_color(c) }
    if new { load(st) }
}

/// The picture on its own, as large as wanted.
pub fn window(ctx: &egui::Context, st: &mut Studio) {
    if !st.pal.reference.window || !st.prefs.color_reference { return }
    let mut r = std::mem::take(&mut st.pal.reference);
    let Some(p) = &mut r.picture else { return };
    let (mut open, mut picked) = (true, None);
    let ratio = p.img.size[0] as f32 / p.img.size[1].max(1) as f32;
    let w = (420.0 * ratio).clamp(260.0, 620.0);
    crate::widgets::by_top(ctx, egui::Id::new("Reference"), None);
    egui::Window::new("Reference").order(egui::Order::Foreground).open(&mut open).collapsible(false).default_pos(ctx.screen_rect().min + vec2(360.0, 110.0)).default_size(vec2(w, w / ratio + 36.0)).min_size(vec2(200.0, 160.0)).show(ctx, |ui| {
        // The line below takes 30 points: any more than what is left, and the window would grow.
        let size = (ui.available_size() - vec2(0.0, 30.0 + ui.spacing().item_spacing.y)).max(vec2(80.0, 60.0));
        let (resp, c) = view(ui, p, size, true);
        picked = c;
        if resp.dragged_by(egui::PointerButton::Middle) { p.pan += resp.drag_delta(); ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing) }
        if let Some(q) = resp.hover_pos() {
            let (y, k) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            match st.view.nav.take() {
                Some(n) if n.fit => (p.zoom, p.pan) = (1.0, Vec2::ZERO),
                Some(n) => { enlarge(p, n.zoom, n.middle - resp.rect.center()); p.pan += n.shift }
                None if st.view.fingers => {}
                None => enlarge(p, k * (y * 0.004).exp(), q - resp.rect.center()),
            }
        }
        ui.allocate_ui_with_layout(vec2(size.x, 30.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            if icons::btn(ui, &ic::ZOOM_ALL, "Show the whole picture").clicked() { (p.zoom, p.pan) = (1.0, Vec2::ZERO) }
            ui.add(egui::Label::new(egui::RichText::new("Click to pick a color. Wheel to zoom, middle button to move.").size(11.5).color(theme::dim())).truncate());
        });
    });
    r.window = open;
    st.pal.reference = r;
    if let Some(c) = picked { st.set_color(c) }
}
/// Zoom by `k`, keeping what is at `at` (from the middle of the view) under the pointer.
fn enlarge(p: &mut Picture, k: f32, at: Vec2) {
    let z = (p.zoom * k).clamp(1.0, 40.0);
    p.pan = if z <= 1.0 { Vec2::ZERO } else { at - (at - p.pan) * (z / p.zoom) };
    p.zoom = z;
}
/// Where the whole picture goes in a view: as large as fits.
fn placed(img: [usize; 2], r: Rect, zoom: f32, pan: Vec2) -> Rect {
    let s = vec2(img[0] as f32, img[1] as f32);
    Rect::from_center_size(r.center() + pan, s * (r.width() / s.x).min(r.height() / s.y) * zoom)
}
fn pixel(img: &ColorImage, x: i64, y: i64) -> Option<Color32> {
    let (w, h) = (img.size[0] as i64, img.size[1] as i64);
    (x >= 0 && y >= 0 && x < w && y < h).then(|| img.pixels[(y * w + x) as usize])
}

/// Draw the picture in a rounded frame. The pointer shows the pixels under it enlarged; pressing
/// picks the one in the middle.
fn view(ui: &mut Ui, p: &mut Picture, size: Vec2, moved: bool) -> (Response, Option<[u8; 4]>) {
    let (r, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let t = p.tex.get_or_insert_with(|| ui.ctx().load_texture("reference", p.img.clone(), Default::default()));
    let q = if moved { placed(p.img.size, r, p.zoom, p.pan) } else { placed(p.img.size, r, 1.0, Vec2::ZERO) };
    let painter = ui.painter_at(r);
    painter.rect_filled(r, 9.0, theme::sunk());
    // Only the part on screen, with rounded corners where it meets the frame.
    let on = q.intersect(r);
    if !on.is_positive() { return (resp, None) }
    let uv = |a: Pos2| pos2((a.x - q.min.x) / q.width(), (a.y - q.min.y) / q.height());
    painter.add(egui::epaint::RectShape { rect: on, rounding: 9.0.into(), fill: Color32::WHITE, stroke: Stroke::NONE, blur_width: 0.0, fill_texture_id: t.id(), uv: Rect::from_min_max(uv(on.min), uv(on.max)) });
    let Some(at) = resp.interact_pointer_pos().or(resp.hover_pos()).filter(|a| on.contains(*a)) else { return (resp, None) };
    let f = uv(at);
    let (x, y) = ((f.x * p.img.size[0] as f32) as i64, (f.y * p.img.size[1] as f32) as i64);
    let Some(c) = pixel(&p.img, x, y).map(|c| c.to_srgba_unmultiplied()).filter(|c| c[3] > 0) else { return (resp, None) };
    if ui.input(|i| i.pointer.middle_down()) { return (resp, None) }
    ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    loupe(ui, &p.img, at, (x, y), c);
    let hit = resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
    (resp, hit.then_some([c[0], c[1], c[2], 255]))
}
fn loupe(ui: &Ui, img: &ColorImage, at: Pos2, (x, y): (i64, i64), c: [u8; 4]) {
    const N: i64 = 4;
    const CELL: f32 = 9.0;
    let side = (2 * N + 1) as f32 * CELL;
    let screen = ui.ctx().screen_rect();
    let mut o = at + vec2(16.0, -side - 40.0);
    if o.x + side + 6.0 > screen.max.x { o.x = at.x - side - 16.0 }
    if o.y < 6.0 { o.y = at.y + 20.0 }
    let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("loupe")));
    let all = Rect::from_min_size(o, vec2(side, side + 24.0));
    p.rect(all.expand(4.0), 9.0, theme::panel(), Stroke::new(1.0_f32, theme::outline()));
    for j in -N..=N { for i in -N..=N {
        let b = Rect::from_min_size(o + vec2((i + N) as f32, (j + N) as f32) * CELL, Vec2::splat(CELL));
        p.rect_filled(b, 0.0, pixel(img, x + i, y + j).unwrap_or(theme::sunk()));
    } }
    let m = Rect::from_min_size(o + Vec2::splat(N as f32 * CELL), Vec2::splat(CELL));
    p.rect_stroke(m.expand(1.0), 1.0, Stroke::new(1.0_f32, Color32::BLACK));
    p.rect_stroke(m, 1.0, Stroke::new(1.0_f32, Color32::WHITE));
    p.circle(pos2(o.x + 9.0, o.y + side + 14.0), 7.0, Color32::from_rgb(c[0], c[1], c[2]), Stroke::new(1.0_f32, theme::empty()));
    p.text(pos2(o.x + 22.0, o.y + side + 14.0), Align2::LEFT_CENTER, format!("{:02x}{:02x}{:02x}", c[0], c[1], c[2]), FontId::monospace(11.5), theme::text());
}

#[cfg(test)]
mod tests {
    use super::*;
    fn quarters() -> tiny_skia::Pixmap {
        let mut p = crate::node_fx::blank(40, 20);
        for (i, px) in p.pixels_mut().iter_mut().enumerate() {
            let (r, g) = (if i % 40 < 20 { 255 } else { 0 }, if i / 40 < 10 { 255 } else { 0 });
            *px = tiny_skia::PremultipliedColorU8::from_rgba(r, g, 0, 255).unwrap();
        }
        p
    }
    #[test]
    fn a_click_picks_the_pixel_under_the_pointer() {
        let mut r = Reference::default();
        r.set("a".into(), &quarters());
        let p = r.picture.as_mut().unwrap();
        let ctx = egui::Context::default();
        let click = |p: &mut Picture, at: Pos2| {
            let mut out = None;
            for down in [None, None, Some(true), Some(false)] {
                let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))), ..Default::default() };
                input.events.push(egui::Event::PointerMoved(at));
                if let Some(pressed) = down { input.events.push(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }) }
                let _ = ctx.run(input, |ctx| { egui::Area::new("a".into()).fixed_pos(pos2(0.0, 0.0)).show(ctx, |ui| { let c = view(ui, p, vec2(200.0, 200.0), true).1; out = out.or(c) }); });
            }
            out
        };
        // 40 x 20 in a square of 200: shown from y 50 to 150.
        assert_eq!(click(p, pos2(20.0, 60.0)), Some([255, 255, 0, 255]));
        assert_eq!(click(p, pos2(180.0, 140.0)), Some([0, 0, 0, 255]));
        assert_eq!(click(p, pos2(20.0, 140.0)), Some([255, 0, 0, 255]));
        assert_eq!(click(p, pos2(20.0, 20.0)), None, "beside the picture");
        // Zoomed at the pointer, the same colour stays under it.
        enlarge(p, 5.0, vec2(-80.0, -40.0));
        assert_eq!(click(p, pos2(20.0, 60.0)), Some([255, 255, 0, 255]));
        assert_eq!(click(p, pos2(20.0, 20.0)), Some([255, 255, 0, 255]), "now covered");
        enlarge(p, 0.01, vec2(30.0, 0.0));
        assert_eq!((p.zoom, p.pan), (1.0, Vec2::ZERO), "zoomed out, it is centred again");
    }
    #[test]
    fn the_window_keeps_its_size() {
        let mut st = Studio::new();
        st.pal.reference.set("a".into(), &quarters());
        st.pal.reference.window = true;
        let ctx = egui::Context::default();
        let mut sizes = vec![];
        for _ in 0..40 {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0))), ..Default::default() };
            let _ = ctx.run(input, |ctx| window(ctx, &mut st));
            sizes.push(ctx.memory(|m| m.area_rect(egui::Id::new("Reference"))).unwrap().size());
        }
        assert!((sizes[39] - sizes[5]).length() < 1.0, "{:?} then {:?}", sizes[5], sizes[39]);
        assert!(st.pal.reference.window);
    }
    #[test]
    fn a_huge_picture_is_reduced() {
        let mut r = Reference::default();
        r.set("b".into(), &crate::node_fx::blank(9000, 30));
        assert_eq!(r.picture.unwrap().img.size, [4096, 13]);
    }
}

//! Vector icons: embedded SVGs rasterised by resvg at the exact pixel size they are shown at.
use crate::theme;
use eframe::egui::{self, load::SizedTexture, vec2, Color32, ColorImage, Painter, Rect, Response, Sense, TextureHandle, TextureOptions, Ui};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub struct Icon { pub name: &'static str, pub svg: &'static [u8] }

type Cache = Arc<Mutex<HashMap<(&'static str, u32, bool), TextureHandle>>>;

fn rasterise(i: &Icon, px: u32, light: bool) -> Option<ColorImage> {
    let tree = resvg::usvg::Tree::from_data(i.svg, &Default::default()).ok()?;
    let mut pm = tiny_skia::Pixmap::new(px, px)?;
    // Blender draws its icons from a fixed sheet: fit what is actually drawn, with a small margin,
    // while keeping the document's own scale when the artwork already fills it.
    let b = tree.root().abs_layer_bounding_box();
    let (w, h) = (tree.size().width(), tree.size().height());
    let inside = b.x() >= -1.0 && b.y() >= -1.0 && b.right() <= w + 1.0 && b.bottom() <= h + 1.0;
    let (cx, cy, side) = if inside { (w / 2.0, h / 2.0, w.max(h)) } else {
        (b.x() + b.width() / 2.0, b.y() + b.height() / 2.0, b.width().max(b.height()) * 1.08)
    };
    let k = px as f32 / side;
    let t = tiny_skia::Transform::from_row(k, 0.0, 0.0, k, px as f32 / 2.0 - cx * k, px as f32 / 2.0 - cy * k);
    resvg::render(&tree, t, &mut pm.as_mut());
    // Monochrome: only coverage is kept, colour comes from the tint.
    // `from_white_alpha` makes its half covered pixels brighter than they are: right for pale icons on
    // dark surfaces, but dark or grey ones on a light surface would get a white fringe.
    let pixels = pm.pixels().iter().map(|p| { let a = p.alpha(); if light { Color32::from_rgba_premultiplied(a, a, a, a) } else { Color32::from_white_alpha(a) } }).collect();
    Some(ColorImage { size: [px as usize; 2], pixels })
}

pub fn texture(ctx: &egui::Context, i: &Icon, points: f32) -> SizedTexture {
    let light = theme::light();
    let px = (points * ctx.pixels_per_point()).round().clamp(4.0, 512.0) as u32;
    let cache = ctx.data_mut(|d| d.get_temp_mut_or_default::<Cache>(egui::Id::new("icons")).clone());
    let mut map = cache.lock().unwrap_or_else(|e| e.into_inner());
    let t = map.entry((i.name, px, light)).or_insert_with(|| {
        let img = rasterise(i, px, light).unwrap_or_else(|| ColorImage::new([1, 1], Color32::TRANSPARENT));
        ctx.load_texture(i.name, img, TextureOptions::LINEAR)
    });
    SizedTexture::new(t.id(), vec2(points, points))
}

pub fn paint(p: &Painter, center: egui::Pos2, size: f32, i: &Icon, c: Color32) {
    let t = texture(p.ctx(), i, size);
    let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    p.image(t.id, p.round_rect_to_pixels(Rect::from_center_size(center, vec2(size, size))), uv, c);
}

fn cell(ui: &mut Ui, size: f32, i: &Icon, on: bool, framed: bool) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    if ui.is_rect_visible(r) {
        let enabled = ui.is_enabled();
        let hot = resp.hovered() && enabled;
        let fill = if on { theme::accent() } else if hot { theme::hover() } else if framed { theme::widget() } else { Color32::TRANSPARENT };
        ui.painter().rect_filled(r, 8.0, fill);
        let c = if !enabled { theme::faded() } else if on { theme::on_accent() } else if hot { theme::strong() } else { ink(ui) };
        paint(ui.painter(), r.center(), (size * 0.7).min(24.0), i, c);
    }
    resp
}

/// The colour of plain icons here: the text's, unless `on_accent` was asked for.
pub fn ink(ui: &Ui) -> Color32 { ui.visuals().widgets.noninteractive.fg_stroke.color }
/// The icons that follow sit on the highlight colour. The dark themes need nothing: their pale ink reads on it.
pub fn on_accent(ui: &mut Ui) { if theme::light() { ui.visuals_mut().widgets.noninteractive.fg_stroke.color = theme::on_accent() } }

/// Flat icon button.
pub fn btn(ui: &mut Ui, i: &Icon, tip: &str) -> Response { cell(ui, 26.0, i, false, false).on_hover_text(crate::shortcuts::shown(tip)) }
pub fn toggle(ui: &mut Ui, v: &mut bool, i: &Icon, tip: &str) -> Response {
    let mut r = cell(ui, 26.0, i, *v, false).on_hover_text(crate::shortcuts::shown(tip));
    if r.clicked() { *v = !*v; r.mark_changed() }
    r
}
/// One choice among several, shown side by side: in the highlight colour once it is the one.
pub fn state(ui: &mut Ui, i: &Icon, on: bool, tip: &str) -> Response { cell(ui, 26.0, i, on, false).on_hover_text(crate::shortcuts::shown(tip)) }
/// Two-icon state switch without a highlight (eye, lock, ...).
pub fn switch(ui: &mut Ui, v: &mut bool, on: &Icon, off: &Icon, tip: &str) -> Response {
    let r = cell(ui, 23.0, if *v { on } else { off }, false, false).on_hover_text(crate::shortcuts::shown(tip));
    if r.clicked() { *v = !*v }
    r
}
pub fn choice<T: PartialEq + Copy>(ui: &mut Ui, v: &mut T, this: T, i: &Icon, tip: &str) -> bool {
    let r = cell(ui, 26.0, i, *v == this, true).on_hover_text(crate::shortcuts::shown(tip));
    if r.clicked() { *v = this }
    r.clicked()
}

pub fn image(ui: &Ui, i: &Icon) -> egui::Image<'static> { image_of(ui, i, 17.0) }
pub fn image_of(ui: &Ui, i: &Icon, size: f32) -> egui::Image<'static> { egui::Image::from_texture(texture(ui.ctx(), i, size)).tint(theme::text()) }
pub fn button<'a>(ui: &Ui, i: &Icon, text: &'a str) -> egui::Button<'a> { egui::Button::image_and_text(image(ui, i), crate::shortcuts::shown(text)) }
/// Icon + label button.
pub fn labeled(ui: &mut Ui, i: &Icon, text: &str) -> Response { let b = button(ui, i, text); ui.add(b) }
/// A line of a menu of the top bar.
pub fn entry(ui: &mut Ui, i: &Icon, text: &str) -> Response { let b = button(ui, i, text).frame(false).min_size(vec2(210.0, 30.0)); ui.add(b) }
pub fn toggle_labeled(ui: &mut Ui, v: &mut bool, i: &Icon, text: &str) -> Response {
    let b = button(ui, i, text).selected(*v).rounding(8.0).stroke(egui::Stroke::NONE);
    let mut r = ui.add(b);
    if r.clicked() { *v = !*v; r.mark_changed() }
    r
}
pub fn menu<R>(ui: &mut Ui, i: &Icon, text: &str, f: impl FnOnce(&mut Ui) -> R) {
    let b = if text.is_empty() { egui::Button::image(image(ui, i)) } else { button(ui, i, text) };
    egui::menu::menu_custom_button(ui, b, f);
}
/// A menu inside a menu: it opens to the side as the pointer reaches it, and an arrow at the end of
/// its line says there is more.
pub fn submenu<R>(ui: &mut Ui, i: &Icon, text: &str, f: impl FnOnce(&mut Ui) -> R) {
    // egui draws the arrow only for a plain text line: the icon goes over the room left for it.
    let r = ui.menu_button(format!("       {text}"), f).response;
    paint(ui.painter(), egui::pos2(r.rect.min.x + ui.spacing().button_padding.x + 8.5, r.rect.center().y), 17.0, i, theme::text());
}
pub fn inline(ui: &mut Ui, i: &Icon) {
    let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
    paint(ui.painter(), r.center(), 17.0, i, ink(ui));
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_icon_renders_something_visible() {
        for i in crate::icon_data::ALL {
            let img = super::rasterise(i, 20, false).unwrap_or_else(|| panic!("{} does not parse", i.name));
            let ink: u32 = img.pixels.iter().map(|p| p.a() as u32).sum();
            assert!(ink > 600, "{} is nearly empty ({ink})", i.name);
        }
    }
}

//! Brush manager: categorised library, live previews, importer and settings.
use crate::app::Studio;
use crate::widgets::List;
use crate::model::LevelKind;
use crate::brush_engine::{preview, Blend, Brush, Filter, Glaze, GrainBlend, Response};
use crate::brush_library::CATEGORIES;
use crate::icon_data as ic;
use crate::{brush_import, brush_library, icons, theme, widgets};
use eframe::egui::{self, pos2, vec2, Color32, ColorImage, Rect, Sense, Stroke, Ui};

fn category_icon(c: &str) -> &'static icons::Icon {
    match CATEGORIES.iter().position(|x| *x == c) {
        Some(0) => &ic::GREASEPENCIL, Some(1) => &ic::STROKE, Some(2) => &ic::TPAINT_HLT, Some(3) => &ic::TEXTURE,
        Some(4) => &ic::SMOOTHCURVE, Some(5) => &ic::TOOL_ERASER, _ => &ic::IMPORT,
    }
}

/// Which brushes are shown: all, the favourites, the last used, one of the built-in families, or everything imported.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Only { #[default] All, Favourites, Recent, Builtin(usize), Imported }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tab { Stroke, Stabilize, Taper, Shape, Grain, Paint, Wet, Color, Dynamics, About }
pub struct BrushUi { thumbs: std::collections::HashMap<(usize, [u32; 2]), (Brush, egui::TextureHandle)>, filter: String, pub only: Only,
    /// The last used brushes as listed: they keep their places while the pointer is over them.
    recent: Vec<String>,
    pub report: Vec<(bool, String)>,
    pub tab: Tab,
    /// Stamp and grain pictures of the settings window, with what they were made from.
    pictures: Vec<(String, egui::TextureHandle)>,
    /// Brush whose settings window is open.
    pub window: Option<usize> }
impl Default for BrushUi { fn default() -> Self { Self { thumbs: Default::default(), filter: String::new(), only: Only::All, recent: vec![], report: vec![], window: None, tab: Tab::Stroke, pictures: vec![] } } }

/// Size of the picture in the settings, and in the list (drawn at less than half that size, sharp on any screen).
const LINE: [u32; 2] = [176, 44];
const ROW: [u32; 2] = [352, 88];
fn thumb(ctx: &egui::Context, st: &mut Studio, i: usize, size: [u32; 2]) -> egui::TextureHandle {
    let b = &st.brushes[i];
    // Size and opacity changes are frequent and barely change the preview: compare everything, regenerate on change.
    if let Some((old, t)) = st.brush_ui.thumbs.get(&(i, size)) { if old == b { return t.clone() } }
    let (w, h) = (size[0] as usize, size[1] as usize);
    let px = if b.preview_stamp {
        // One stamp in the middle of the picture.
        let one = crate::brush_engine::stamp_preview(b, h as u32);
        let mut px = vec![0u8; w * h * 4];
        let x = (w - h) / 2;
        for y in 0..h { px[(y * w + x) * 4..(y * w + x + h) * 4].copy_from_slice(&one[y * h * 4..(y + 1) * h * 4]) }
        px
    } else if size == ROW {
        // Drawn smaller than it is: a thicker mark keeps thin brushes easy to see.
        preview(&Brush { size: b.size * 1.6, taper: b.taper * 2.0, ..b.clone() }, size[0], size[1])
    } else { preview(b, size[0], size[1]) };
    let t = ctx.load_texture("brush", ColorImage::from_rgba_premultiplied([w, h], &px), egui::TextureOptions::LINEAR);
    st.brush_ui.thumbs.insert((i, size), (b.clone(), t.clone()));
    t
}

/// Use a brush, and say so when the layer cannot show it.
pub fn pick(st: &mut Studio, i: usize) {
    if st.brush_index() == i { return }
    st.pick_brush(i);
    let name = st.brushes[i].name.clone();
    st.status = match st.active_kind() {
        Some(LevelKind::Vector) => format!("Brush: {name}. Brush presets paint on Raster and Toon Raster layers; this Vector layer draws clean lines."),
        _ if st.tool == crate::tools::Tool::Eraser => format!("Eraser brush: {name}"),
        _ => format!("Brush: {name}"),
    };
}
pub fn ui(ui: &mut Ui, st: &mut Studio) {
    // Presets only shape raster strokes: on other layers the Brush tool draws lines of one kind.
    if let Some(k) = st.active_kind().filter(|k| *k == LevelKind::Vector) {
        egui::Frame::none().fill(theme::card()).rounding(10.0).inner_margin(8.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(egui::RichText::new(format!("This is a {} layer: the Brush tool draws clean lines here. Brush presets paint on Raster and Toon Raster layers.", k.name())).size(11.5).color(theme::soft())).wrap());
        });
    }
    let imported = st.brushes.iter().any(|b| !CATEGORIES.contains(&b.category.as_str()));
    if !imported && st.brush_ui.only == Only::Imported { st.brush_ui.only = Only::All }
    let full = ui.available_rect_before_wrap();
    // A narrow panel keeps the icons of the rail only.
    let names = full.width() >= 230.0;
    let rail_w = if names { 94.0 } else { 28.0 };
    let edge = full.min.x + rail_w + 3.0;
    // The rail reaches the edges of the card, past the margins of its contents.
    let ground = Rect::from_min_max(full.min - vec2(9.0, 5.0), pos2(edge, full.max.y + 9.0));
    ui.painter().rect_filled(ground, egui::Rounding { sw: 10.0, ..Default::default() }, theme::mix(theme::panel(), theme::sunk(), 0.5));
    let mut left = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(full.min - vec2(3.0, 0.0), pos2(full.min.x - 3.0 + rail_w, full.max.y))).id_salt("brush rail"));
    rail(&mut left, st, names, imported);
    let mut right = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(edge + 8.0, full.min.y), full.max)).id_salt("brush list"));
    list(&mut right, st);
    ui.allocate_rect(full, Sense::hover());
}

/// The families, on the left: everything, favourites and last used, then one line per family, and Import at the bottom.
fn rail(ui: &mut Ui, st: &mut Studio, names: bool, imported: bool) {
    const GAP: f32 = 2.0;
    const RULE: f32 = 9.0;
    let mut lines: Vec<(Only, &'static icons::Icon, &str, &str)> = vec![
        (Only::All, &ic::BRUSHES_ALL, "All", "All brushes"),
        (Only::Favourites, &ic::STAR_OFF, "Favourites", "Favourite brushes: click the star of a brush to add it"),
        (Only::Recent, &ic::TIME, "Recent", "Last used brushes"),
    ];
    for (i, short) in ["Sketch", "Ink", "Paint", "Charcoal", "Airbrush"].into_iter().enumerate() { lines.push((Only::Builtin(i), category_icon(CATEGORIES[i]), short, CATEGORIES[i])) }
    if imported { lines.push((Only::Imported, &ic::FILE_FOLDER, "Imported", "Imported brushes and copies")) }
    let room = ui.available_height();
    let n = lines.len() as f32 + 1.0;
    // Lines get a little lower in a low panel, then scroll.
    let h = ((room - RULE - n * GAP) / n).clamp(24.0, 30.0);
    ui.spacing_mut().item_spacing.y = GAP;
    egui::ScrollArea::vertical().id_salt("brush rail").auto_shrink(false).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show_list(ui, |ui| {
        let searching = !st.brush_ui.filter.trim().is_empty();
        for (k, (only, icon, short, tip)) in lines.iter().enumerate() {
            if k == 3 {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), RULE - GAP), Sense::hover());
                ui.painter().hline(r.x_range().shrink(8.0_f32.min(r.width() / 4.0)), r.center().y, Stroke::new(1.0_f32, theme::rule()));
            }
            if rail_line(ui, icon, short, tip, names, h, !searching && st.brush_ui.only == *only) { st.brush_ui.only = *only; st.brush_ui.filter.clear() }
        }
        ui.add_space((room - RULE - n * (h + GAP)).max(0.0));
        if rail_line(ui, &ic::IMPORT, "Import…", "Import Procreate .brush and .brushset, or Photoshop .abr", names, h, false) { import_dialog(st) }
    });
}
fn rail_line(ui: &mut Ui, icon: &icons::Icon, name: &str, tip: &str, names: bool, h: f32, on: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    let p = ui.painter();
    if on || resp.hovered() { p.rect_filled(r, 8.0, if on { theme::accent() } else { theme::hover() }); }
    let ink = if on { theme::over(true) } else { theme::soft() };
    icons::paint(p, if names { r.left_center() + vec2(15.0, 0.0) } else { r.center() }, 15.0, icon, if on { theme::stroke(true) } else { ink });
    if names {
        let g = one_line(ui, name, 11.5, r.width() - 30.0);
        p.galley(pos2(r.min.x + 28.0, r.center().y - g.size().y / 2.0), g, ink);
    }
    resp.on_hover_text(tip).clicked()
}

/// What the favourites and the last used brushes are remembered by.
pub fn key(b: &Brush) -> String { format!("{}/{}", b.category, b.name) }
fn favourite(st: &Studio, i: usize) -> bool { let k = key(&st.brushes[i]); st.prefs.brush_favourites.contains(&k) }
fn toggle_favourite(st: &mut Studio, i: usize) {
    let k = key(&st.brushes[i]);
    let l = &mut st.prefs.brush_favourites;
    if l.contains(&k) { l.retain(|x| *x != k) } else { l.push(k) }
}
/// Brushes to show, in order. A search looks through every family.
fn shown(st: &Studio) -> Vec<usize> {
    let q = st.brush_ui.filter.trim().to_lowercase();
    let mut order: Vec<&str> = CATEGORIES.to_vec();
    for b in &st.brushes { if !order.contains(&b.category.as_str()) { order.push(&b.category) } }
    let mut all: Vec<usize> = (0..st.brushes.len()).collect();
    all.sort_by_key(|i| order.iter().position(|c| *c == st.brushes[*i].category));
    if !q.is_empty() { all.retain(|i| st.brushes[*i].name.to_lowercase().contains(&q)); return all }
    match st.brush_ui.only {
        Only::All => {}
        Only::Favourites => all.retain(|i| favourite(st, *i)),
        Only::Recent => return st.brush_ui.recent.iter().filter_map(|k| st.brushes.iter().position(|b| key(b) == *k)).collect(),
        Only::Builtin(c) => all.retain(|i| st.brushes[*i].category == CATEGORIES[c]),
        Only::Imported => all.retain(|i| !CATEGORIES.contains(&st.brushes[*i].category.as_str())),
    }
    all
}
fn list(ui: &mut Ui, st: &mut Studio) {
    ui.add(egui::TextEdit::singleline(&mut st.brush_ui.filter).margin(vec2(8.0, 4.0)).hint_text("Search brushes").desired_width(ui.available_width() - 16.0));
    // A brush just picked goes first, but not under the pointer that picked it.
    if !ui.rect_contains_pointer(ui.available_rect_before_wrap()) { st.brush_ui.recent.clone_from(&st.prefs.brush_recent) }
    let list = shown(st);
    let only = st.brush_ui.only;
    // A list of its own per family: another one starts from its top.
    egui::ScrollArea::vertical().id_salt(("blist", format!("{only:?}"))).auto_shrink(false).show_list(ui, |ui| {
        // The middle button held only scrolls through the list, as in the timeline.
        let panning = widgets::middle_pan(ui, "blist", st.prefs.timeline_pan);
        ui.spacing_mut().item_spacing.y = 3.0;
        if list.is_empty() {
            let t = if !st.brush_ui.filter.trim().is_empty() { "No brush matches" } else if only == Only::Favourites { "Click the star of a brush to keep it here." } else { "The brushes you use come here." };
            ui.add(egui::Label::new(egui::RichText::new(t).size(11.5).color(theme::dim())).wrap());
        }
        let mut set = String::new();
        for i in list {
            // Imported brushes under the name of the file they came with.
            if only == Only::Imported && st.brush_ui.filter.trim().is_empty() && st.brushes[i].category != set {
                set.clone_from(&st.brushes[i].category);
                let t = set.strip_prefix("Imported: ").unwrap_or(&set);
                ui.add(egui::Label::new(egui::RichText::new(t).size(11.0).color(theme::dim())).truncate());
            }
            line(ui, st, i, panning);
        }
    });
}
/// One brush: its name, its star, and a large stroke under them.
fn line(ui: &mut Ui, st: &mut Studio, i: usize, panning: bool) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
    if !ui.is_rect_visible(r) { return }
    cell(ui, st, i, r, panning, 10.0, |ui, st, r| {
        let on = st.brush_index() == i;
        let t = thumb(ui.ctx(), st, i, ROW);
        let p = ui.painter_at(r);
        let w = (r.width() - 12.0).clamp(1.0, 160.0);
        let img = Rect::from_center_size(pos2(r.center().x, r.min.y + 33.0), vec2(w, w * ROW[1] as f32 / ROW[0] as f32));
        p.image(t.id(), img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), theme::stroke(on));
        let g = one_line(ui, &st.brushes[i].name, 10.0, r.width() - 34.0);
        p.galley(pos2(r.min.x + 10.0, r.min.y + 5.0), g, if on { theme::over(true) } else { theme::soft() });
    });
    if i >= st.brushes.len() { return }
    let (on, fav) = (st.brush_index() == i, favourite(st, i));
    if panning || !(fav || on || ui.rect_contains_pointer(r)) { return }
    let s = Rect::from_min_size(pos2(r.max.x - 24.0, r.min.y), vec2(24.0, 24.0));
    let resp = ui.interact(s, ui.id().with(("star", i)), Sense::click()).on_hover_text(if fav { "Remove from favourites" } else { "Add to favourites" });
    let ink = if on { theme::stroke(true) } else if fav || resp.hovered() { theme::text() } else { theme::dim() };
    icons::paint(ui.painter(), s.center(), 13.0, if fav { &ic::STAR_ON } else { &ic::STAR_OFF }, ink);
    if resp.clicked() { toggle_favourite(st, i) }
}
/// Text on one line, cut with an ellipsis where it is too long.
fn one_line(ui: &Ui, t: &str, size: f32, w: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(t.into(), egui::FontId::proportional(size), Color32::PLACEHOLDER);
    job.wrap = egui::text::TextWrapping::truncate_at_width(w.max(8.0));
    ui.fonts(|f| f.layout_job(job))
}
/// The place of brush `i`: background, choice, menu and tooltip.
fn cell(ui: &mut Ui, st: &mut Studio, i: usize, r: Rect, panning: bool, round: f32, draw: impl FnOnce(&mut Ui, &mut Studio, Rect)) {
    let resp = ui.interact(r, ui.id().with(("brush", i)), Sense::click());
    let on = st.brush_index() == i;
    ui.painter().rect_filled(r, round, if on { theme::accent() } else if resp.hovered() && !panning { theme::hover() } else { theme::sunk() });
    draw(ui, st, r);
    // Chosen on press: a pen that moves a little while tapping makes a drag, not a click,
    // and the brush would silently stay what it was.
    // The left button only: the middle one scrolls, the right one opens the menu.
    let left = ui.input(|i| i.pointer.primary_pressed() && !i.pointer.middle_down() && !i.pointer.secondary_down());
    if !panning && (resp.is_pointer_button_down_on() && left || resp.clicked_by(egui::PointerButton::Primary)) { pick(st, i) }
    if st.brush_ui.window == Some(i) { ui.painter().rect_stroke(r, round, Stroke::new(1.5_f32, theme::select())); }
    let name = st.brushes[i].name.clone();
    resp.on_hover_text(format!("{name}\nClick to use, right-click for more")).context_menu(|ui| brush_menu(ui, st, i));
}

/// Import several files and keep a report in the panel: what came in, and what went wrong.
pub fn import(st: &mut Studio, files: &[std::path::PathBuf]) {
    st.brush_ui.report.clear();
    let (mut n, mut bad) = (0, 0);
    for f in files {
        let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        match brush_import::import(f) {
            Ok(v) => {
                n += v.brushes.len();
                st.brush_ui.report.push((true, format!("{name}: {} brush(es) imported", v.brushes.len())));
                st.brush_ui.report.extend(v.notes.into_iter().map(|n| (true, n)));
                st.brushes.extend(v.brushes.into_iter().map(|b| b.sane()));
            }
            Err(e) => { bad += 1; st.brush_ui.report.push((false, format!("{name}: {e}"))) }
        }
    }
    if n > 0 { st.pick_brush(st.brushes.len() - n); st.save_brushes(); st.brush_ui.only = Only::Imported; st.brush_ui.filter.clear() }
    st.status = match (n, bad) {
        (0, _) => st.brush_ui.report.first().map_or(String::new(), |r| r.1.clone()),
        (n, 0) => format!("{n} brush(es) imported"),
        (n, b) => format!("{n} brush(es) imported, {b} file(s) failed"),
    };
}

fn response_ui(ui: &mut Ui, c: &mut Response) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width().min(240.0), 90.0), Sense::click_and_drag());
    crate::widgets::holds(ui, r);
    let p = ui.painter_at(r);
    p.rect_filled(r, 10.0, theme::sunk());
    let at = |i: usize, v: f32| pos2(r.min.x + r.width() * i as f32 / 4.0, r.max.y - r.height() * v);
    if let Some(q) = resp.interact_pointer_pos() {
        let i = ((q.x - r.min.x) / r.width() * 4.0).round().clamp(0.0, 4.0) as usize;
        c[i] = ((r.max.y - q.y) / r.height()).clamp(0.0, 1.0);
    }
    let pts: Vec<_> = (0..5).map(|i| at(i, c[i])).collect();
    for q in &pts { p.circle_filled(*q, 4.5, theme::select()); }
    p.add(egui::Shape::line(pts, Stroke::new(1.5_f32, theme::accent())));
}

/// Settings, Duplicate, Delete. Built-in brushes cannot be deleted; deleting the brush in use
/// moves to its neighbour.
fn brush_menu(ui: &mut Ui, st: &mut Studio, i: usize) {
    ui.set_min_width(180.0);
    if i >= st.brushes.len() { return }
    ui.label(egui::RichText::new(&st.brushes[i].name).strong().color(theme::strong()));
    if icons::labeled(ui, &ic::OPTIONS, "Settings…").clicked() { st.brush_ui.window = Some(i); ui.close_menu() }
    let fav = favourite(st, i);
    if icons::labeled(ui, if fav { &ic::STAR_ON } else { &ic::STAR_OFF }, if fav { "Remove from favourites" } else { "Add to favourites" }).clicked() { toggle_favourite(st, i); ui.close_menu() }
    if icons::labeled(ui, &ic::DUPLICATE, "Duplicate").clicked() { duplicate(st, i); ui.close_menu() }
    let own = st.brushes[i].imported;
    let r = ui.add_enabled(own, icons::button(ui, &ic::TRASH, "Delete"));
    if r.on_disabled_hover_text("Built-in brushes cannot be deleted. Duplicate one to make it yours.").clicked() { delete(st, i); ui.close_menu() }
}
fn duplicate(st: &mut Studio, i: usize) {
    let mut b = st.brushes[i].clone();
    b.name += " copy";
    (b.imported, b.category) = (true, if b.category.starts_with("Imported") { b.category } else { "Imported: My brushes".into() });
    // A name of its own: favourites and recent brushes go by it.
    let first = b.name.clone();
    for n in 2.. { if st.brushes.iter().all(|x| key(x) != key(&b)) { break } b.name = format!("{first} {n}") }
    st.add_brush(b);
}
fn delete(st: &mut Studio, i: usize) {
    if !st.brushes.get(i).is_some_and(|b| b.imported) { return }
    let (name, k) = (st.brushes[i].name.clone(), key(&st.brushes[i]));
    st.remove_brush(i);
    if st.brushes.iter().all(|b| key(b) != k) { for l in [&mut st.prefs.brush_favourites, &mut st.prefs.brush_recent] { l.retain(|x| *x != k) } }
    st.brush_ui.thumbs.clear();
    st.brush_ui.window = match st.brush_ui.window { Some(w) if w == i => None, Some(w) if w > i => Some(w - 1), w => w };
    st.status = format!("Brush {name} deleted");
}

/// Import from Edit > Preferences: file picker, then the same report as dropped files.
pub fn import_dialog(st: &mut Studio) {
    crate::web::pick(st, &[("Brushes", &["brush", "brushset", "abr"])], true, |st, l| import(st, &l));
}
/// The last import, line by line.
pub fn report(ui: &mut Ui, st: &mut Studio) {
    if st.brush_ui.report.is_empty() { return }
    egui::Frame::none().fill(theme::card()).rounding(10.0).inner_margin(8.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        for (ok, t) in &st.brush_ui.report {
            ui.add(egui::Label::new(egui::RichText::new(t).size(11.5).color(if *ok { theme::soft() } else { theme::tone(Color32::from_rgb(0xf0, 0x80, 0x70)) })).wrap());
        }
    });
}

/// Every setting of one brush, in a window of its own.
pub fn window(ctx: &egui::Context, st: &mut Studio) {
    let Some(i) = st.brush_ui.window.filter(|i| *i < st.brushes.len()) else { st.brush_ui.window = None; return };
    let mut open = true;
    let h = (ctx.screen_rect().height() - 120.0).clamp(300.0, 720.0);
    crate::widgets::by_top(ctx, egui::Id::new("brush settings"), None);
    egui::Window::new(format!("Brush Settings: {}", st.brushes[i].name)).id(egui::Id::new("brush settings")).order(egui::Order::Foreground)
        .open(&mut open).collapsible(false).resizable(true).default_size(vec2(400.0, h)).default_pos(ctx.screen_rect().center() - vec2(200.0, h / 2.0)).show(ctx, |ui| {
        actions(ui, st, i);
        if i >= st.brushes.len() { return }
        ui.add_space(4.0);
        tabs(ui, st);
        ui.add_space(4.0);
        egui::ScrollArea::vertical().id_salt("brush settings scroll").auto_shrink([false, true]).max_height(h - 150.0).show_list(ui, |ui| {
            ui.set_max_width(ui.available_width() - 8.0);
            if i < st.brushes.len() { settings(ui, st, i) }
        });
    });
    if !open { st.brush_ui.window = None; st.save_brushes() }
}
fn actions(ui: &mut Ui, st: &mut Studio, i: usize) {
    let t = thumb(ui.ctx(), st, i, LINE);
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 64.0), Sense::hover());
    ui.painter().rect_filled(r, 12.0, theme::sunk());
    ui.painter().image(t.id(), r.shrink2(vec2(10.0, 8.0)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), theme::stroke(false));
    ui.horizontal_wrapped(|ui| {
        if icons::labeled(ui, &ic::TOOL_BRUSH, "Paint  (B)").clicked() { st.set_tool(crate::tools::Tool::Brush); st.pick_brush(i) }
        if icons::labeled(ui, &ic::TOOL_ERASER, "Erase  (E)").clicked() { st.set_tool(crate::tools::Tool::Eraser); st.pick_brush(i) }
        if icons::labeled(ui, &ic::DUPLICATE, "Duplicate").clicked() { duplicate(st, i); st.brush_ui.window = Some(st.brushes.len() - 1) }
        let own = st.brushes[i].imported;
        if ui.add_enabled_ui(own, |ui| icons::labeled(ui, &ic::TRASH, "Delete")).inner.on_disabled_hover_text("Built-in brushes cannot be deleted. Duplicate one to make it yours.").clicked() { delete(st, i) }
    });
    if !st.brushes.get(i).is_some_and(|b| b.imported) { ui.weak("Built-in brush: changes are kept from one session to the next. Duplicate it to keep the original as it is."); }
}

/// One page per subject, chosen with the tabs above.
fn tabs(ui: &mut Ui, st: &mut Studio) {
    let w = ((ui.available_width() - 4.0 * 4.0) / 5.0).floor();
    let list = [
        (Tab::Stroke, &ic::STROKE, "Stroke"), (Tab::Stabilize, &ic::SMOOTHCURVE, "Stabilize"), (Tab::Taper, &ic::SHARPCURVE, "Taper"),
        (Tab::Shape, &ic::BRUSH_DATA, "Shape"), (Tab::Grain, &ic::TEXTURE, "Grain"), (Tab::Paint, &ic::SHADING_RENDERED, "Rendering"),
        (Tab::Wet, &ic::MOD_WAVE, "Wet mix"), (Tab::Color, &ic::COLOR, "Color"), (Tab::Dynamics, &ic::STYLUS_PRESSURE, "Dynamics"),
        (Tab::About, &ic::INFO, "Properties"),
    ];
    for row in list.chunks(5) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (t, icon, name) in row {
                let on = st.brush_ui.tab == *t;
                let (r, resp) = ui.allocate_exact_size(vec2(w, 44.0), Sense::click());
                ui.painter().rect_filled(r, 10.0, if on { theme::accent() } else if resp.hovered() { theme::hover() } else { theme::card() });
                let c = if on { theme::on_accent() } else { theme::text() };
                icons::paint(ui.painter(), r.center() - vec2(0.0, 8.0), 16.0, icon, c);
                ui.painter().text(r.center() + vec2(0.0, 11.0), egui::Align2::CENTER_CENTER, *name, egui::FontId::proportional(10.5), c);
                if resp.clicked() { st.brush_ui.tab = *t }
            }
        });
    }
}
fn picked_image(shape: bool) -> Option<Result<std::sync::Arc<crate::brush_engine::Tip>, String>> {
    let f = crate::web::FileDialog::new().add_filter("Images", &["png", "jpg", "jpeg", "tif", "tiff"]).pick_file()?;
    Some(std::fs::read(&f).map_err(|e| e.to_string()).and_then(|d| crate::brush_import::tip(&d, false, shape)))
}
/// A square picture made once for each set of values that shape it.
fn picture(ui: &Ui, st: &mut Studio, key: String, n: u32, make: impl FnOnce() -> Vec<u8>) -> egui::TextureHandle {
    if let Some(t) = st.brush_ui.pictures.iter().find(|p| p.0 == key) { return t.1.clone() }
    let t = ui.ctx().load_texture("brush picture", ColorImage::from_rgba_premultiplied([n as usize, n as usize], &make()), egui::TextureOptions::LINEAR);
    st.brush_ui.pictures.push((key, t.clone()));
    if st.brush_ui.pictures.len() > 8 { drop(st.brush_ui.pictures.remove(0)) }
    t
}
/// The picture on the left, its controls on the right.
fn showcase(ui: &mut Ui, t: &egui::TextureHandle, caption: &str, ground: Color32, controls: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(128.0, 128.0), Sense::hover());
            ui.painter().rect_filled(r, 12.0, ground);
            egui::Image::from_texture((t.id(), vec2(116.0, 116.0))).rounding(8.0).paint_at(ui, r.shrink(6.0));
            ui.add_sized([128.0, 16.0], egui::Label::new(egui::RichText::new(caption).size(11.0).color(theme::dim())));
        });
        ui.vertical(|ui| { ui.set_width(ui.available_width()); controls(ui) });
    });
    ui.add_space(6.0);
}
pub fn settings(ui: &mut Ui, st: &mut Studio, i: usize) {
    let mut note = None;
    let s = |ui: &mut Ui, v: &mut f32, a: f32, z: f32, n: &str| { widgets::slider(ui, n, v, a..=z); };
    // Ranges are shown in percent where Procreate does.
    let pct = |ui: &mut Ui, v: &mut f32, n: &str, tip: &str| {
        let mut p = *v * 100.0;
        let r = ui.scope(|ui| widgets::slider(ui, n, &mut p, 0.0..=100.0)).response;
        if !tip.is_empty() { r.on_hover_text(tip); }
        *v = p / 100.0;
    };
    let heading = |ui: &mut Ui, t: &str| { ui.add_space(4.0); ui.label(egui::RichText::new(t).strong().color(theme::soft())); };
    match st.brush_ui.tab {
        Tab::Stroke => {
            let b = &mut st.brushes[i];
            heading(ui, "Stroke properties");
            widgets::slider_log(ui, "Size", &mut b.size, 1.0..=600.0);
            widgets::slider_log(ui, "Spacing (share of the stamp)", &mut b.spacing, 0.01..=4.0);
            pct(ui, &mut b.spacing_jitter, "Spacing jitter", "Stamps fall closer together or further apart at random");
            s(ui, &mut b.scatter, 0.0, 3.0, "Jitter (scatter)");
            pct(ui, &mut b.falloff, "Fall-off", "The stroke fades out along its length");
            heading(ui, "Stamps");
            let mut n = b.count as usize;
            if widgets::slider_int(ui, "Count", &mut n, 1..=16) { b.count = n as u32 }
            pct(ui, &mut b.count_jitter, "Count jitter", "");
            pct(ui, &mut b.flow, "Flow", "How much paint each stamp lays down");
        }
        Tab::Stabilize => {
            let b = &mut st.brushes[i];
            heading(ui, "StreamLine");
            pct(ui, &mut b.smoothing, "Amount", "Steadies wobbly lines: the line follows a little behind the pen, and comes to it at the end of the stroke. Vector and Toon Raster layers use the Smooth of Tool Properties instead");
            heading(ui, "Stabilization");
            pct(ui, &mut b.stabilize, "Amount", "Averages the pen over time on slow strokes; quick ones follow the pen");
            heading(ui, "Motion filtering");
            pct(ui, &mut b.motion_filter, "Amount", "Removes the small shakes of the hand");
            pct(ui, &mut b.motion_expression, "Expression", "Keeps some of the filtered movement, for a livelier line");
            heading(ui, "Pressure");
            pct(ui, &mut b.p_smoothing, "Pressure smoothing", "Evens out sudden changes of pressure");
        }
        Tab::Taper => {
            let b = &mut st.brushes[i];
            heading(ui, "Length");
            s(ui, &mut b.taper, 0.0, 400.0, "Start (px)");
            s(ui, &mut b.taper_end, 0.0, 400.0, "End (px)");
            if b.taper_end > 0.0 { ui.weak("The end is laid when the pen lifts, so the last stamps appear then."); }
            heading(ui, "Tip");
            pct(ui, &mut b.tip_size, "Tip size", "Size at the very end of the taper");
            pct(ui, &mut b.tip_opacity, "Tip opacity", "Opacity at the very end of the taper");
            s(ui, &mut b.tip_sharpness, 0.2, 5.0, "Tip sharpness");
            crate::widgets::check(ui, &mut b.taper_classic, "Classic taper (straight instead of eased)");
            ui.weak("One taper for pen and mouse alike: the input reaching the app does not tell them apart.");
        }
        Tab::Shape => {
            let b = st.brushes[i].clone();
            let key = format!("stamp {:p} {} {} {}", b.tip.as_ref().map_or(std::ptr::null(), |t| std::sync::Arc::as_ptr(t)), b.hardness, b.roundness, b.angle);
            let t = picture(ui, st, key, 128, || crate::brush_engine::stamp_preview(&b, 128));
            let caption = if b.tip.is_some() { "Stamp image" } else { "Round tip (built in)" };
            let b = &mut st.brushes[i];
            showcase(ui, &t, caption, Color32::from_gray(0x12), |ui| {
                if icons::labeled(ui, &ic::IMPORT, if b.tip.is_some() { "Replace stamp…" } else { "Load stamp…" }).on_hover_text("PNG, JPEG or TIFF. White paints, black stays empty.").clicked() {
                    match picked_image(true) { Some(Ok(t)) => b.tip = Some(t), Some(Err(e)) => note = Some(e), None => {} }
                }
                if b.tip.is_some() && icons::labeled(ui, &ic::LOOP_BACK, "Back to the round tip").clicked() { b.tip = None }
                if b.tip.is_none() { s(ui, &mut b.hardness, 0.0, 1.0, "Hardness") }
                else { s(ui, &mut b.stamp_hardness, 0.0, 1.0, "Hardness") }
                if b.tip.is_some() && icons::labeled(ui, &ic::IMAGE_ALPHA, "Invert stamp").clicked() {
                    if let Some(t) = &b.tip { let (w, h, d) = &t.mips[0]; b.tip = crate::brush_engine::Tip::new(*w, *h, d.iter().map(|v| 255 - v).collect()).map(std::sync::Arc::new) }
                }
            });
            heading(ui, "Filtering");
            ui.horizontal(|ui| for (f, n, t) in [(Filter::Classic, "Classic", "Smooth: blended between pixels"), (Filter::Improved, "Improved", "Crisper small stamps, read from a sharper copy"), (Filter::None, "None", "Hard pixel edges")] {
                ui.selectable_value(&mut b.filter, f, n).on_hover_text(t);
            });
            heading(ui, "Scatter");
            s(ui, &mut b.scatter, 0.0, 3.0, "Scatter");
            let mut n = b.count as usize;
            if widgets::slider_int(ui, "Count", &mut n, 1..=16) { b.count = n as u32 }
            pct(ui, &mut b.count_jitter, "Count jitter", "");
            heading(ui, "Rotation");
            s(ui, &mut b.angle, -180.0, 180.0, "Angle");
            crate::widgets::check(ui, &mut b.follow, "Follows the stroke direction");
            pct(ui, &mut b.rot_jitter, "Random rotation", "Each stamp turns at random");
            crate::widgets::check(ui, &mut b.random_start, "Random starting angle for each stroke");
            crate::widgets::check(ui, &mut b.oriented, "Oriented to the screen").on_hover_text("The angle stays put on screen when you turn the view");
            crate::widgets::check(ui, &mut b.tilt_azimuth, "Follow the pen's direction (azimuth)").on_hover_text("The stamp turns to where the pen leans");
            heading(ui, "Form");
            s(ui, &mut b.roundness, 0.05, 1.0, "Roundness");
            pct(ui, &mut b.roundness_jitter, "Roundness jitter", "");
            pct(ui, &mut b.size_jitter, "Size jitter", "");
            ui.horizontal(|ui| { crate::widgets::check(ui, &mut b.flip_x, "Random flip X"); crate::widgets::check(ui, &mut b.flip_y, "Random flip Y"); });
        }
        Tab::Grain => {
            let b = st.brushes[i].clone();
            // Without a grain of its own, the paper it would get is shown, dimmed.
            let g = b.grain.clone().unwrap_or_else(brush_library::paper);
            let key = format!("grain {:p}", std::sync::Arc::as_ptr(&g));
            let t = picture(ui, st, key, 128, || crate::brush_engine::grain_preview(&g, 128));
            let b = &mut st.brushes[i];
            let caption = if b.grain.is_some() { "Grain in use" } else { "Paper (off)" };
            showcase(ui, &t, caption, if b.grain.is_some() { theme::sunk() } else { Color32::from_gray(0x12) }, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let now = b.grain.clone();
                    let same = |g: &std::sync::Arc<crate::brush_engine::Tip>| now.as_ref().is_some_and(|n| **n == **g);
                    if ui.selectable_label(now.is_none(), "None").clicked() { b.grain = None }
                    for (n, g) in [("Paper", brush_library::paper()), ("Rough", brush_library::rough()), ("Canvas", brush_library::canvas_weave()), ("Fine", brush_library::fine()), ("Blotches", brush_library::blotch())] {
                        if ui.selectable_label(same(&g), n).clicked() { b.grain = Some(g); if b.grain_depth <= 0.0 { b.grain_depth = 0.4 } }
                    }
                });
                if icons::labeled(ui, &ic::IMPORT, "Load grain…").on_hover_text("A seamless texture. White lets paint through.").clicked() {
                    match picked_image(false) { Some(Ok(t)) => { b.grain = Some(t); if b.grain_depth <= 0.0 { b.grain_depth = 0.4 } } Some(Err(e)) => note = Some(e), None => {} }
                }
            });
            ui.add_enabled_ui(b.grain.is_some(), |ui| {
                heading(ui, "Mode");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut b.grain_moving, true, "Moving").on_hover_text("The grain travels with each stamp, rolling along the stroke");
                    ui.selectable_value(&mut b.grain_moving, false, "Texturized").on_hover_text("The grain stays fixed to the paper, like real paper tooth");
                });
                if b.grain_moving {
                    let mut m = b.grain_movement * 100.0;
                    widgets::slider(ui, "Movement (%)", &mut m, 0.0..=300.0);
                    b.grain_movement = m / 100.0;
                    ui.weak("0%: every stamp shows the same patch. 100%: the grain rolls along with the pen. Above: it is dragged faster than the pen.");
                    pct(ui, &mut b.grain_streak, "Streak", "Stretches the grain along the stroke, like dry paint dragged across paper");
                    widgets::slider_log(ui, "Scale", &mut b.grain_scale, 0.05..=20.0);
                    ui.horizontal(|ui| {
                        ui.label("Zoom");
                        ui.selectable_value(&mut b.grain_follow_size, true, "Follows size").on_hover_text("The grain grows and shrinks with the brush");
                        ui.selectable_value(&mut b.grain_follow_size, false, "Cropped").on_hover_text("The grain keeps its size, whatever the brush size");
                    });
                    heading(ui, "Rotation");
                    s(ui, &mut b.grain_rotation, -180.0, 180.0, "Angle");
                    crate::widgets::check(ui, &mut b.grain_rot_follow, "Follows the stroke");
                    pct(ui, &mut b.grain_rot_jitter, "Random", "Each stamp turns its grain at random");
                } else {
                    widgets::slider_log(ui, "Scale", &mut b.grain_scale, 0.05..=20.0);
                    s(ui, &mut b.grain_rotation, -180.0, 180.0, "Rotation");
                    heading(ui, "Offset");
                    ui.add_enabled_ui(!b.grain_auto_offset, |ui| {
                        s(ui, &mut b.grain_offset[0], -1000.0, 1000.0, "Offset X");
                        s(ui, &mut b.grain_offset[1], -1000.0, 1000.0, "Offset Y");
                    });
                    crate::widgets::check(ui, &mut b.grain_auto_offset, "Auto-offset: a new start for each stroke");
                }
                heading(ui, "Depth");
                pct(ui, &mut b.grain_depth, "Depth", "How much the grain shows");
                pct(ui, &mut b.grain_depth_min, "Depth minimum", "Share of the depth left at the lightest pressure; 100% keeps the depth whatever the pressure");
                if b.grain_moving { pct(ui, &mut b.grain_depth_jitter, "Depth jitter", "Each stamp shows the grain more or less") }
                heading(ui, "Look");
                s(ui, &mut b.grain_contrast, -1.0, 3.0, "Contrast");
                s(ui, &mut b.grain_brightness, -1.0, 1.0, "Brightness");
                let mut m = b.grain_mode();
                widgets::row(ui, "Blend mode", None, |ui| egui::ComboBox::from_id_salt("gbm").selected_text(m.name()).show_ui(ui, |ui| {
                    for g in GrainBlend::ALL { ui.selectable_value(&mut m, g, g.name()); }
                }));
                b.grain_blend = Some(m);
                b.grain_multiply = m == GrainBlend::Multiply;
            });
        }
        Tab::Paint => {
            let b = &mut st.brushes[i];
            heading(ui, "Rendering mode");
            ui.horizontal_wrapped(|ui| for (g, n, t) in [
                (Glaze::Light, "Light glaze", "Stamps build up softly by their flow"), (Glaze::Uniform, "Uniform glaze", "Overlapping stamps do not darken"),
                (Glaze::Intense, "Intense glaze", "Builds up faster"), (Glaze::Heavy, "Heavy glaze", "Full coverage at once, whatever the flow"),
            ] { ui.selectable_value(&mut b.glaze, g, n).on_hover_text(t); });
            heading(ui, "Paint");
            s(ui, &mut b.opacity, 0.01, 1.0, "Opacity");
            pct(ui, &mut b.flow, "Flow", "");
            pct(ui, &mut b.opacity_jitter, "Opacity jitter", "");
            pct(ui, &mut b.wet_edges, "Wet edges", "Pigment gathers where the stroke fades");
            pct(ui, &mut b.burnt_edges, "Burnt edges", "Darker rims where the stroke fades");
            crate::widgets::check(ui, &mut b.luminance, "Luminance blending").on_hover_text("Colours mix in linear light, as paint does: overlaps stay bright instead of turning muddy");
            widgets::row(ui, "Blend mode", None, |ui| egui::ComboBox::from_id_salt("bbm").selected_text(format!("{:?}", b.blend)).show_ui(ui, |ui| {
                for m in Blend::ALL { ui.selectable_value(&mut b.blend, m, format!("{m:?}")); }
            }));
        }
        Tab::Wet => {
            let b = &mut st.brushes[i];
            heading(ui, "Wet mix");
            pct(ui, &mut b.dilution, "Dilution", "How much water: diluted paint lays less colour");
            pct(ui, &mut b.charge, "Charge", "How much paint the brush takes back as it goes");
            pct(ui, &mut b.attack, "Attack", "How strongly the paint is laid down");
            pct(ui, &mut b.wet, "Pull", "How much of the paint already there is dragged along");
            pct(ui, &mut b.grade, "Grade", "Light pressure carries less paint");
            pct(ui, &mut b.blur, "Blur", "The paint picked up is blurred over the stamp");
            pct(ui, &mut b.wet_jitter, "Wetness jitter", "Pull varies from stamp to stamp");
            if b.wet <= 0.0 { ui.weak("Wet mixing starts once Pull is above zero."); }
        }
        Tab::Color => {
            let b = &mut st.brushes[i];
            heading(ui, "Stamp colour jitter");
            pct(ui, &mut b.hue_jitter, "Hue", "");
            pct(ui, &mut b.sat_jitter, "Saturation", "");
            pct(ui, &mut b.light_jitter, "Lightness", "");
            pct(ui, &mut b.dark_jitter, "Darkness", "");
            widgets::row(ui, "Secondary colour", None, |ui| crate::color_picker::button(ui, "secondary", &mut b.secondary));
            pct(ui, &mut b.secondary_jitter, "Secondary mix", "Each stamp moves towards the secondary colour at random");
            heading(ui, "Stroke colour jitter");
            pct(ui, &mut b.stroke_hue_jitter, "Hue", "One variation for the whole stroke");
            pct(ui, &mut b.stroke_sat_jitter, "Saturation", "");
            pct(ui, &mut b.stroke_light_jitter, "Lightness", "");
            pct(ui, &mut b.stroke_dark_jitter, "Darkness", "");
            heading(ui, "Colour pressure");
            pct(ui, &mut b.p_hue, "Hue", "Light pressure shifts the hue");
            pct(ui, &mut b.p_sat, "Saturation", "Light pressure lowers the saturation");
            pct(ui, &mut b.p_light, "Brightness", "Light pressure raises the brightness");
            pct(ui, &mut b.p_secondary, "Secondary mix", "Light pressure moves towards the secondary colour");
        }
        Tab::Dynamics => {
            let b = &mut st.brushes[i];
            heading(ui, "Pressure");
            pct(ui, &mut b.p_size, "Size", "");
            pct(ui, &mut b.p_opacity, "Opacity", "");
            pct(ui, &mut b.p_flow, "Flow", "");
            pct(ui, &mut b.p_bleed, "Bleed", "Light pressure softens the edge of the stamp");
            widgets::sub(ui, "Pressure curve", |ui| response_ui(ui, &mut b.pressure_curve));
            heading(ui, "Speed");
            pct(ui, &mut b.v_size, "Size", "");
            pct(ui, &mut b.v_opacity, "Opacity", "");
            widgets::sub(ui, "Speed curve", |ui| response_ui(ui, &mut b.velocity_curve));
            heading(ui, "Tilt");
            s(ui, &mut b.tilt_angle, 0.0, 60.0, "Starts at (°)");
            pct(ui, &mut b.tilt_size, "Size", "A leaning pen paints wider, up to three times");
            pct(ui, &mut b.tilt_opacity, "Opacity", "A leaning pen paints more transparent");
            pct(ui, &mut b.tilt_flow, "Flow", "A leaning pen lays less paint");
            pct(ui, &mut b.tilt_bleed, "Bleed", "A leaning pen has a softer edge");
            crate::widgets::check(ui, &mut b.tilt_azimuth, "Follow the pen's direction (azimuth)").on_hover_text("The stamp turns to where the pen leans");
            ui.weak(match st.view.tilt {
                Some(t) => format!("0° is an upright pen. Yours last leant {:.0}°.", t[0].hypot(t[1])),
                None => "0° is an upright pen. No tilt received yet: move your pen over the window. Some pens have none.".into(),
            });
        }
        Tab::About => {
            let b = &mut st.brushes[i];
            heading(ui, "Brush");
            let old = key(b);
            widgets::row(ui, "Name", None, |ui| ui.add(egui::TextEdit::singleline(&mut b.name).margin(vec2(8.0, 4.0)).desired_width((ui.available_width() - 90.0).max(80.0))));
            // A renamed brush stays a favourite.
            let new = key(b);
            if new != old { for l in [&mut st.prefs.brush_favourites, &mut st.prefs.brush_recent] { for k in l.iter_mut().filter(|k| **k == old) { k.clone_from(&new) } } }
            widgets::row(ui, "Author", None, |ui| ui.add(egui::TextEdit::singleline(&mut b.author).margin(vec2(8.0, 4.0)).desired_width((ui.available_width() - 90.0).max(80.0))));
            ui.add(egui::TextEdit::multiline(&mut b.notes).hint_text("Notes").desired_rows(3).desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                ui.label("Brush list shows");
                ui.selectable_value(&mut b.preview_stamp, false, "A stroke");
                ui.selectable_value(&mut b.preview_stamp, true, "The stamp");
            });
            heading(ui, "Behaviour");
            crate::widgets::check(ui, &mut b.erase_own, "Erase with this brush's stamp and grain").on_hover_text("Otherwise the eraser uses a plain round tip of the same size");
            crate::widgets::check(ui, &mut b.oriented, "Oriented to the screen");
            heading(ui, "Limits");
            let mut lo = b.min_size;
            let mut hi = b.max_size.min(2000.0);
            widgets::slider_log(ui, "Minimum size (px)", &mut lo, 0.5..=600.0);
            widgets::slider_log(ui, "Maximum size (px)", &mut hi, 1.0..=2000.0);
            (b.min_size, b.max_size) = (lo.min(hi), hi.max(lo));
            let (mut lo, mut hi) = (b.min_opacity, b.max_opacity);
            pct(ui, &mut lo, "Minimum opacity", "");
            pct(ui, &mut hi, "Maximum opacity", "");
            (b.min_opacity, b.max_opacity) = (lo.min(hi), hi.max(lo));
        }
    }
    if let Some(e) = note { st.status = format!("Image not usable: {e}") }
}
#[cfg(test)]
mod middle_tests {
    use super::*;
    #[test]
    fn the_middle_button_scrolls_the_list_and_picks_nothing() {
        let mut st = Studio::new();
        let ctx = egui::Context::default();
        let mut t = 0.0;
        let mut run = |st: &mut Studio, ev: Vec<egui::Event>| {
            t += 0.05;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 260.0))), time: Some(t), events: ev, ..Default::default() };
            let _ = ctx.run(input, |ctx| { egui::CentralPanel::default().show(ctx, |u| super::ui(u, st)); });
        };
        let last = st.brushes.len() - 1;
        st.pick_brush(last);
        for _ in 0..3 { run(&mut st, vec![]) }
        let q = egui::pos2(250.0, 210.0);
        let before = st.brush_index();
        run(&mut st, vec![egui::Event::PointerMoved(q)]);
        run(&mut st, vec![egui::Event::PointerButton { pos: q, button: egui::PointerButton::Middle, pressed: true, modifiers: Default::default() }]);
        for k in 1..6 { run(&mut st, vec![egui::Event::PointerMoved(q + vec2(0.0, -15.0 * k as f32))]) }
        run(&mut st, vec![egui::Event::PointerButton { pos: q + vec2(0.0, -75.0), button: egui::PointerButton::Middle, pressed: false, modifiers: Default::default() }]);
        run(&mut st, vec![]);
        assert_eq!(st.brush_index(), before, "the middle button picks nothing");
        // The list moved: the left button now lands on another brush than before the scroll.
        for pressed in [true, false] { run(&mut st, vec![egui::Event::PointerButton { pos: q, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]) }
        let scrolled = st.brush_index();
        assert_ne!(scrolled, before, "the left button picks");
        let mut fresh = Studio::new();
        fresh.pick_brush(last);
        let ctx2 = egui::Context::default();
        let mut t2 = 0.0;
        let mut run2 = |st: &mut Studio, ev: Vec<egui::Event>| {
            t2 += 0.05;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 260.0))), time: Some(t2), events: ev, ..Default::default() };
            let _ = ctx2.run(input, |ctx| { egui::CentralPanel::default().show(ctx, |u| super::ui(u, st)); });
        };
        for _ in 0..3 { run2(&mut fresh, vec![]) }
        run2(&mut fresh, vec![egui::Event::PointerMoved(q)]);
        for pressed in [true, false] { run2(&mut fresh, vec![egui::Event::PointerButton { pos: q, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]) }
        assert_ne!(fresh.brush_index(), scrolled, "without the scroll, the same spot holds another brush");
    }

    /// One frame of the panel in a window `w` wide, and the shapes it painted.
    fn frame(ctx: &egui::Context, st: &mut Studio, w: f32, t: f64, events: Vec<egui::Event>) {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(w, 420.0))), time: Some(t), events, ..Default::default() };
        let _ = ctx.run(input, |ctx| { egui::CentralPanel::default().show(ctx, |u| super::ui(u, st)); });
    }
    fn click(ctx: &egui::Context, st: &mut Studio, w: f32, t: &mut f64, q: egui::Pos2) {
        let b = |pressed| egui::Event::PointerButton { pos: q, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for e in [vec![egui::Event::PointerMoved(q)], vec![], vec![b(true)], vec![b(false)], vec![]] { *t += 0.4; frame(ctx, st, w, *t, e) }
    }
    #[test]
    fn a_star_keeps_a_brush_and_does_not_pick_it() {
        let (mut st, ctx, mut t) = (Studio::new(), egui::Context::default(), 0.0);
        st.prefs.brush_favourites.clear();
        st.pick_brush(20);
        for _ in 0..3 { t += 0.1; frame(&ctx, &mut st, 330.0, t, vec![]) }
        // The first line: its star is in its top right corner, before the scroll bar.
        let y = 8.0 + 26.0 + 14.0;
        let x = (290..322).step_by(4).map(|x| x as f32).find(|x| {
            click(&ctx, &mut st, 330.0, &mut t, pos2(*x, y));
            !st.prefs.brush_favourites.is_empty()
        }).expect("a star");
        assert_eq!(st.prefs.brush_favourites, [key(&st.brushes[0])]);
        st.pick_brush(20);
        click(&ctx, &mut st, 330.0, &mut t, pos2(x, y));
        assert!(st.prefs.brush_favourites.is_empty(), "a second click takes it out");
        assert_eq!(st.brush_index(), 20, "the star picks nothing");
    }
    #[test]
    fn families_favourites_recent_and_search_show_their_brushes() {
        let mut st = Studio::new();
        assert_eq!(shown(&st).len(), st.brushes.len());
        st.brush_ui.only = Only::Builtin(1);
        assert!(!shown(&st).is_empty() && shown(&st).iter().all(|i| st.brushes[*i].category == CATEGORIES[1]));
        st.brush_ui.filter = "pencil".into();
        assert!(shown(&st).contains(&0), "a search looks everywhere");
        st.brush_ui.filter.clear();
        (st.prefs.brush_favourites, st.prefs.brush_recent) = (vec![], vec![]);
        toggle_favourite(&mut st, 9);
        st.brush_ui.only = Only::Favourites;
        assert_eq!(shown(&st), [9]);
        for i in [3, 5, 3, 7] { st.pick_brush(i) }
        st.brush_ui.recent = st.prefs.brush_recent.clone();
        st.brush_ui.only = Only::Recent;
        assert_eq!(shown(&st), [7, 3, 5], "the last one first, each once");
        for i in 0..20 { st.pick_brush(i) }
        assert_eq!(st.prefs.brush_recent.len(), crate::prefs::RECENT_BRUSHES);
        let back = serde_json::from_str::<crate::prefs::Prefs>(&serde_json::to_string(&st.prefs).unwrap()).unwrap();
        assert_eq!((&back.brush_favourites, &back.brush_recent), (&st.prefs.brush_favourites, &st.prefs.brush_recent));
    }
    #[test]
    fn copies_have_names_of_their_own_and_a_deleted_one_leaves_the_lists() {
        let mut st = Studio::new();
        let n = st.brushes.len();
        duplicate(&mut st, 0);
        duplicate(&mut st, 0);
        assert_ne!(st.brushes[n].name, st.brushes[n + 1].name);
        toggle_favourite(&mut st, n);
        let k = key(&st.brushes[n]);
        delete(&mut st, n);
        assert!(!st.prefs.brush_favourites.contains(&k) && !st.prefs.brush_recent.contains(&k));
    }
    #[test]
    fn the_rail_changes_family_at_any_width() {
        for w in [330.0, 180.0, 60.0] {
            let (mut st, ctx, mut t) = (Studio::new(), egui::Context::default(), 0.0);
            st.brush_ui.filter = "pencil".into();
            for _ in 0..3 { t += 0.1; frame(&ctx, &mut st, w, t, vec![]) }
            click(&ctx, &mut st, w, &mut t, pos2(18.0, 8.0 + 3.5 * 32.0 + 9.0));
            assert_eq!(st.brush_ui.only, Only::Builtin(0), "{w}");
            assert!(st.brush_ui.filter.is_empty());
        }
    }
}

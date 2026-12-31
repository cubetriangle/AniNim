//! Modal overlays: splash screen, document setup, unsaved changes and Apply Video.
use crate::app::Studio;
use crate::widgets::List;
use crate::icon_data as ic;
use crate::icons;
use crate::model::{Drawing, Profile, Project, Raster};
use crate::raster_tools::Cm;
use crate::{media, theme, widgets};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Id, Key, Order, Rect, Sense, Ui};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// What was asked for while the scene had unsaved changes.
#[derive(Clone, PartialEq, Debug)]
pub enum Then { Quit, New, Open(Option<PathBuf>), Recover(crate::autosave::Found) }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Purpose { Splash, New, Edit }
/// Document settings being edited.
#[derive(Clone)]
pub struct Setup { pub purpose: Purpose, pub w: u32, pub h: u32, pub fps: f32, pub profile: Profile, /** No paper under the drawings. */ pub clear: bool, pub lock: bool, pub extend: bool,
    /// A size of one's own, asked for with the Custom button.
    pub own: bool,
    /// Upright: kept for the presets that follow a square.
    pub tall: bool }
impl Setup {
    pub fn of(p: &Project, purpose: Purpose) -> Self { Setup { purpose, w: p.width, h: p.height, fps: p.fps, profile: p.profile, clear: p.background[3] == 0, lock: false, extend: true, own: false, tall: p.width < p.height } }
    pub fn apply(&self, p: &mut Project) {
        if self.extend { extend(p, self.w, self.h) }
        (p.width, p.height, p.fps, p.profile) = (self.w.clamp(16, 7680), self.h.clamp(16, 7680), self.fps.clamp(1.0, 120.0), self.profile);
        if self.clear != (p.background[3] == 0) { p.background[3] = if self.clear { 0 } else { 255 } }
    }
}
pub struct Apply { pub obj: u32, from: usize, to: usize, every: usize }
/// Canvas of a layer's drawings, when it is not the camera's.
pub struct LayerSize { pub level: u32, w: u32, h: u32, lock: bool, resize: bool }

const PRESETS: [(&str, u32, u32); 7] = [
    ("HD", 1280, 720), ("Full HD", 1920, 1080), ("4K UHD", 3840, 2160), ("Cinema 2K", 2048, 1080),
    ("Scope", 1920, 804), ("Classic 4:3", 1440, 1080), ("Square", 1080, 1080),
];

/// Give every pixel drawing at least the new size, centred, so the new area can be drawn on.
pub fn extend(p: &mut Project, w: u32, h: u32) {
    for d in p.levels.values_mut().flat_map(|l| l.drawings.values_mut()) { refit(d, w, h, true) }
}
/// A pixel drawing on a canvas of another size, centred: larger only when `grow`, exactly
/// that size otherwise (cropped where it is smaller).
pub fn refit(d: &mut Drawing, w: u32, h: u32, grow: bool) {
    {
        let (ow, oh) = match d { Drawing::Raster(r) => (r.w, r.h), Drawing::Toonz(c) => (c.w, c.h), _ => return };
        let (nw, nh) = if grow { (ow.max(w), oh.max(h)) } else { (w.max(1), h.max(1)) };
        if (nw, nh) == (ow, oh) { return }
        // Overlap of both canvases, centred on each other.
        let (cw, ch) = (ow.min(nw) as usize, oh.min(nh) as usize);
        let (sx, sy) = (((ow as usize) - cw) / 2, ((oh as usize) - ch) / 2);
        let (x, y) = (((nw as usize) - cw) / 2, ((nh as usize) - ch) / 2);
        let (ow, nw2) = (ow as usize, nw as usize);
        let rows = (0..ch).map(|r| ((r + sy) * ow + sx, (r + y) * nw2 + x));
        let ow = cw as u32;
        match d {
            Drawing::Raster(r) => {
                let mut n = Raster::new(nw, nh);
                let (from, to) = (r.px.full(), n.px.edit());
                for (a, b) in rows { to[b * 4..(b + ow as usize) * 4].copy_from_slice(&from[a * 4..(a + ow as usize) * 4]) }
                n.px.trim();
                *d = Drawing::Raster(Arc::new(n));
            }
            Drawing::Toonz(c) => {
                let mut n = Cm::new(nw, nh);
                let (from, to) = (c.px.full(), n.px.edit());
                for (a, b) in rows { to[b..b + ow as usize].copy_from_slice(&from[a..a + ow as usize]) }
                n.px.trim();
                *d = Drawing::Toonz(Arc::new(n));
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- shared look

/// A card in the middle of the window that takes every click. Its height follows its contents.
pub fn modal(ctx: &egui::Context, id: &str, width: f32, f: impl FnOnce(&mut Ui)) { window(ctx, id, width, 60.0, None, f); }
/// The size of a dialog that can be resized: its width, and the height of the part of it that
/// stretches. The rest of its height follows its contents.
struct Stretch { size: egui::Vec2, least: egui::Vec2, usual: egui::Vec2 }
/// How far from an edge of the dialog it can be taken, on either side.
const EDGE: f32 = 5.0;
/// The edges and corners of a dialog, dragged to resize it: the opposite side stays where it is.
/// A double click gives the usual size back. Returns the card's new place.
fn edges(ui: &Ui, id: &str, r: Rect, s: &mut Stretch) -> Option<Rect> {
    use egui::CursorIcon as C;
    let screen = ui.ctx().screen_rect().shrink(6.0);
    let mut new = None;
    // The corners come last, above the edges they end.
    for (x, y, icon) in [(-1, 0, C::ResizeHorizontal), (1, 0, C::ResizeHorizontal), (0, -1, C::ResizeVertical), (0, 1, C::ResizeVertical),
        (-1, -1, C::ResizeNwSe), (1, 1, C::ResizeNwSe), (1, -1, C::ResizeNeSw), (-1, 1, C::ResizeNeSw)] {
        let side = |d: i32, lo: f32, hi: f32| match d { -1 => (lo - EDGE, lo + EDGE), 1 => (hi - EDGE, hi + EDGE), _ => (lo + EDGE, hi - EDGE) };
        let ((x0, x1), (y0, y1)) = (side(x, r.min.x, r.max.x), side(y, r.min.y, r.max.y));
        let mut zone = Rect::from_min_max(pos2(x0, y0), pos2(x1, y1));
        if x != 0 && y != 0 { zone = zone.expand(4.0) }
        let key = Id::new(("modal-edge", id, x, y));
        let resp = ui.interact(zone, key, Sense::click_and_drag()).on_hover_and_drag_cursor(icon);
        if resp.double_clicked() {
            let size = r.size() + s.usual - s.size;
            s.size = s.usual;
            new = Some(Rect::from_center_size(r.center(), size));
            continue;
        }
        // Everything is counted from where the drag began, so that the edge stays under the pointer.
        if resp.drag_started_by(egui::PointerButton::Primary) { ui.data_mut(|d| d.insert_temp(key, (r, s.size))) }
        if !resp.dragged_by(egui::PointerButton::Primary) { continue }
        let Some((from, size)) = ui.data(|d| d.get_temp::<(Rect, egui::Vec2)>(key)) else { continue };
        let Some(by) = ui.input(|i| Some(i.pointer.interact_pos()? - i.pointer.press_origin()?)) else { continue };
        let least = from.size() - size + s.least;
        let mut to = from;
        let low = |at: f32, end: f32, edge: f32| at.max(edge.min(end)).min(end);
        let high = |at: f32, end: f32, edge: f32| at.min(edge.max(end)).max(end);
        match x { -1 => to.min.x = low(from.min.x + by.x, from.max.x - least.x, screen.min.x), 1 => to.max.x = high(from.max.x + by.x, from.min.x + least.x, screen.max.x), _ => {} }
        match y { -1 => to.min.y = low(from.min.y + by.y, from.max.y - least.y, screen.min.y), 1 => to.max.y = high(from.max.y + by.y, from.min.y + least.y, screen.max.y), _ => {} }
        s.size = size + to.size() - from.size();
        new = Some(to);
    }
    new
}
/// A dialog over everything, dragged by its top, which is `head` points tall, and resized by its
/// edges when it has a `stretch`. Tells when a click lands outside it.
fn window(ctx: &egui::Context, id: &str, width: f32, head: f32, stretch: Option<&mut Stretch>, f: impl FnOnce(&mut Ui)) -> bool {
    let screen = ctx.screen_rect();
    let mut outside = false;
    let key = Id::new(("modal", id));
    let layer = egui::LayerId::new(Order::Foreground, key);
    let now = ctx.cumulative_pass_nr();
    let (h, last): (f32, u64) = ctx.data(|d| d.get_temp(key)).unwrap_or((0.0, 0));
    // Above every floating panel when it appears; its own popups stay above it afterwards.
    if last + 2 < now { ctx.move_to_top(layer) }
    egui::Area::new(key).order(Order::Foreground).fixed_pos(screen.min).movable(false).constrain(false).show(ctx, |ui| {
        let (_, bg) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
        let w = width.min(screen.width() - 20.0);
        let size = vec2(w, h.min(screen.height() - 12.0));
        let moved = Id::new(("modal-moved", id));
        let mut off: egui::Vec2 = ctx.data(|d| d.get_temp(moved)).unwrap_or_default();
        // Its top always stays on screen, to take it back by.
        let room = (screen.size() + size) / 2.0 - vec2(60.0, 60.0);
        let keep = |v: egui::Vec2| vec2(v.x.clamp(-room.x, room.x), v.y.clamp((size.y - screen.height()) / 2.0, room.y));
        off = keep(off);
        let r = Rect::from_center_size(screen.center() + off, size);
        // Whether the drag began on the top of the card is settled once, when it starts: checking the
        // press point against the card as it moves stopped it short of where the pointer went.
        let grab = Id::new(("modal-grab", id));
        if bg.drag_started_by(egui::PointerButton::Primary) {
            let on = ctx.input(|i| i.pointer.press_origin()).is_some_and(|q| r.contains(q) && q.y < r.min.y + head);
            ctx.data_mut(|d| d.insert_temp(grab, on));
        }
        let held: bool = ctx.data(|d| d.get_temp(grab)).unwrap_or(false);
        if !bg.dragged() && held { ctx.data_mut(|d| d.insert_temp(grab, false)) }
        if bg.dragged_by(egui::PointerButton::Primary) && held {
            off = keep(off + bg.drag_delta());
            ctx.data_mut(|d| d.insert_temp(moved, off));
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        outside = bg.clicked() && bg.interact_pointer_pos().is_some_and(|q| !r.contains(q));
        if h > 1.0 { ui.painter().rect(r, 16.0, theme::panel(), egui::Stroke::new(1.0_f32, theme::outline())); } else { ui.set_invisible() }
        let inner = Rect::from_min_max(r.min + vec2(22.0, 20.0), pos2(r.max.x - 22.0, r.min.y + 4000.0));
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
        c.set_clip_rect(r.shrink(1.0));
        if h <= 1.0 { c.set_clip_rect(screen) }
        c.spacing_mut().item_spacing = vec2(8.0, 8.0);
        f(&mut c);
        let mut used = c.min_rect().height() + 40.0;
        // Not before its height is known.
        if let Some(to) = stretch.filter(|_| h > 1.0).and_then(|s| edges(ui, id, r, s)) {
            // The contents take their new size on the next pass: the card is already placed for it.
            used += to.height() - r.height();
            ctx.data_mut(|d| d.insert_temp(moved, to.center() - screen.center()));
            ctx.request_repaint();
        }
        if (used - h).abs() > 0.5 { ctx.request_repaint() }
        ctx.data_mut(|d| d.insert_temp(key, (used, now)));
    });
    outside
}
fn heading(ui: &mut Ui, icon: &icons::Icon, title: &str, text: &str) {
    ui.horizontal(|ui| {
        // Text that can be selected would keep the dialog from being dragged by it.
        ui.style_mut().interaction.selectable_labels = false;
        let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
        ui.painter().rect_filled(r, 12.0, theme::card());
        icons::paint(ui.painter(), r.center(), 22.0, icon, theme::text());
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(egui::RichText::new(title).size(15.0).strong().color(theme::strong()));
            ui.add(egui::Label::new(egui::RichText::new(text).color(theme::soft())).wrap());
        });
    });
    ui.add_space(8.0);
}
/// Button of a dialog; the main one carries the accent.
fn action(ui: &mut Ui, text: &str, main: bool) -> bool {
    let font = FontId::proportional(13.0);
    let w = ui.fonts(|f| f.layout_no_wrap(text.into(), font.clone(), theme::text()).size().x).max(48.0) + 36.0;
    let (r, resp) = ui.allocate_exact_size(vec2(w, 34.0), Sense::click());
    let on = ui.is_enabled();
    let fill = match (main && on, resp.hovered() && on) { (true, true) => theme::accent_hot(), (true, _) => theme::accent(), (_, true) => theme::hover(), _ => theme::widget() };
    ui.painter().rect_filled(r, 11.0, fill);
    ui.painter().text(r.center(), Align2::CENTER_CENTER, text, font, if !on { theme::dim() } else if main { theme::on_accent() } else { theme::text() });
    resp.clicked() && on
}
/// Buttons at the bottom right, given from the main one to the least important. Returns the clicked one.
fn actions(ui: &mut Ui, list: &[&str]) -> Option<usize> {
    ui.add_space(8.0);
    let mut hit = None;
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        for (i, t) in list.iter().enumerate() { if action(ui, t, i == 0) { hit = Some(i) } }
    });
    hit
}
fn chip(ui: &mut Ui, text: &str, on: bool) -> bool {
    let font = FontId::proportional(12.0);
    let w = ui.fonts(|f| f.layout_no_wrap(text.into(), font.clone(), theme::text()).size().x) + 22.0;
    let (r, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
    ui.painter().rect_filled(r, 9.0, if on { theme::accent() } else if resp.hovered() { theme::hover() } else { theme::card() });
    ui.painter().text(r.center(), Align2::CENTER_CENTER, text, font, if on { theme::on_accent() } else { theme::text() });
    resp.clicked()
}
/// Width and height in pixels, optionally locked together, with the ratio they make.
fn size_row(ui: &mut Ui, w: &mut u32, h: &mut u32, lock: &mut bool, max_h: u32, prefix: &str) {
    ui.horizontal(|ui| {
        let (w0, h0) = (*w, *h);
        ui.label("Width");
        let a = ui.add_sized([74.0, 26.0], egui::DragValue::new(w).range(16..=7680).suffix(" px")).changed();
        ui.label("Height");
        let b = ui.add_sized([74.0, 26.0], egui::DragValue::new(h).range(16..=max_h).suffix(" px")).changed();
        if *lock && a { *h = ((*w as f32 * h0 as f32 / w0 as f32).round() as u32).clamp(16, max_h) }
        if *lock && b { *w = ((*h as f32 * w0 as f32 / h0 as f32).round() as u32).clamp(16, 7680) }
        icons::switch(ui, lock, &ic::LOCKED, &ic::UNLOCKED, "Keep the aspect ratio");
        ui.weak(format!("{prefix}{}", ratio(*w, *h)));
    });
}
fn caption(ui: &mut Ui, t: &str) { ui.label(egui::RichText::new(t).size(12.0).color(theme::dim())); }
fn ratio(w: u32, h: u32) -> String {
    let g = { let (mut a, mut b) = (w.max(1), h.max(1)); while b > 0 { (a, b) = (b, a % b) } a };
    if w / g <= 32 && h / g <= 32 { format!("{}:{}", w / g, h / g) } else { format!("{:.2}:1", w as f32 / h.max(1) as f32) }
}

// ---------------------------------------------------------------- dialogs

pub fn show(ctx: &egui::Context, st: &mut Studio) {
    if st.ask.is_some() { unsaved(ctx, st) }
    else if st.apply_job.is_some() { applying(ctx, st) }
    else if st.left_out.is_some() { left_out(ctx, st) }
    else if st.apply.is_some() { apply_dialog(ctx, st) }
    else if st.recover { recover(ctx, st) }
    else if st.setup.is_some() { setup(ctx, st) }
    else if st.layer_size.is_some() { layer_size(ctx, st) }
}

fn unsaved(ctx: &egui::Context, st: &mut Studio) {
    let Some(then) = st.ask.clone() else { return };
    let mut hit = None;
    modal(ctx, "unsaved", 440.0, |ui| {
        let what = match then { Then::Quit => "quitting", Then::New => "starting a new document", Then::Open(_) | Then::Recover(_) => "opening another scene" };
        heading(ui, &ic::FILE_TICK, &format!("Save changes to “{}”?", st.project.name), &format!("If you don't save before {what}, your changes will be lost."));
        hit = actions(ui, &["Save", "Don't Save", "Cancel"]);
    });
    ctx.input(|i| if i.key_pressed(Key::Escape) { hit = Some(2) } else if i.key_pressed(Key::Enter) { hit = Some(0) });
    match hit {
        Some(0) => if st.save(false) { st.ask = None; st.proceed(then) },
        Some(1) => { st.ask = None; st.proceed(then) }
        Some(_) => st.ask = None,
        None => {}
    }
}

/// The copies left by an AniNim that did not close properly.
fn recover(ctx: &egui::Context, st: &mut Studio) {
    let (mut pick, mut drop, mut later) = (None, None, false);
    let asked = Id::new("recover-delete");
    let sure: Option<PathBuf> = ctx.data(|d| d.get_temp(asked));
    modal(ctx, "recover", 520.0, |ui| {
        heading(ui, &ic::FILE_REFRESH, "Recover unsaved work?", "AniNim did not close properly. These automatic copies have changes that were not saved.");
        egui::ScrollArea::vertical().max_height(300.0).show_list(ui, |ui| for f in &st.auto.found {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
            ui.painter().rect_filled(r, 12.0, theme::card());
            let (tex, _, line) = recent_info(ui, &f.file());
            recent_picture(ui, &tex, Rect::from_min_size(r.min + vec2(6.0, 6.0), vec2(82.0, 46.0)), 8.0);
            let mut left = r.max.x;
            {
                let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(10.0, 12.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
                if action(ui, "Recover", true) { pick = Some(f.clone()) }
                // Deleting is asked twice: there is no other copy.
                if sure.as_ref() == Some(&f.dir) { if action(ui, "Delete?", false) { drop = Some(f.clone()) } }
                else if icons::btn(ui, &ic::TRASH, "Delete this copy").clicked() { ui.data_mut(|d| d.insert_temp(asked, f.dir.clone())) }
                left = ui.min_rect().min.x;
            }
            let p = ui.painter().with_clip_rect(Rect::from_min_max(pos2(r.min.x + 98.0, r.min.y), pos2(left - 6.0, r.max.y)));
            p.text(pos2(r.min.x + 98.0, r.center().y - 9.0), Align2::LEFT_CENTER, &f.name, FontId::proportional(12.5), theme::text());
            p.text(pos2(r.min.x + 98.0, r.center().y + 10.0), Align2::LEFT_CENTER, line, FontId::proportional(11.0), theme::dim());
        });
        ui.label(egui::RichText::new("Not Now keeps them: File > Recover unsaved work.").size(11.5).color(theme::dim()));
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), egui::Layout::right_to_left(egui::Align::Center), |ui| later = action(ui, "Not Now", false));
    });
    if let Some(f) = drop { st.auto.forget(&f) }
    if later || st.auto.found.is_empty() || ctx.input(|i| i.key_pressed(Key::Escape)) { st.recover = false }
    if let Some(f) = pick { st.recover = false; st.guard(Then::Recover(f)) }
}

fn setup(ctx: &egui::Context, st: &mut Studio) {
    let Some(mut s) = st.setup.take() else { return };
    let mut done = None;
    let splash = s.purpose == Purpose::Splash;
    let recent: Vec<PathBuf> = st.prefs.recent.iter().filter(|p| p.exists()).cloned().collect();
    let mut grid = st.prefs.recent_grid;
    let screen = ctx.screen_rect().size();
    let most = vec2((screen.x - 20.0).max(SPLASH_LEAST.x), (screen.y - 52.0).max(430.0));
    let usual = SPLASH.min(most);
    let size = st.prefs.welcome_size.map_or(usual, |[w, h]| vec2(w, h).max(SPLASH_LEAST).min(most));
    let mut stretch = Stretch { size, least: SPLASH_LEAST.min(most), usual };
    let outside = window(ctx, if splash { "splash" } else { "setup" }, if splash { size.x } else if s.purpose == Purpose::New { 420.0 } else { 580.0 }, if splash { 66.0 } else { 60.0 }, splash.then_some(&mut stretch), |ui| {
        if splash {
            // A new scene on the left, the recent ones on the right. Its top moves it about, its
            // edges resize it.
            let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), size.y), Sense::hover());
            let left = ((all.width() + 44.0) * 0.306).clamp(262.0, 300.0);
            let card = Rect::from_min_max(all.min - vec2(21.0, 19.0), pos2(all.min.x - 22.0 + left, all.max.y + 19.0));
            ui.painter().rect_filled(card, egui::Rounding { nw: 15.0, sw: 15.0, ne: 0.0, se: 0.0 }, theme::sunk());
            let pane = Rect::from_min_max(all.min - vec2(2.0, 0.0), pos2(card.max.x - 20.0, all.max.y));
            if new_scene(&mut child(ui, pane), &mut s) { done = Some(Then::New) }
            let pane = Rect::from_min_max(pos2(card.max.x + 20.0, all.min.y), all.max + vec2(2.0, 0.0));
            if let Some(t) = recent_scenes(&mut child(ui, pane), &recent, &mut grid) { done = Some(t) }
        } else {
            let (t, d) = if s.purpose == Purpose::New { ("New Document", "Choose the picture, the colors and the timing.") } else { ("Setup Document", "Camera, colors and timing of the current document.") };
            heading(ui, if s.purpose == Purpose::New { &ic::FILE_NEW } else { &ic::SCENE_DATA }, t, d);
            if s.purpose == Purpose::Edit { custom(ui, &mut s); presets_folded(ui, &mut s) } else { ui.add_space(4.0); form(ui, &mut s); ui.add_space(8.0) }
            if s.purpose == Purpose::Edit { crate::widgets::check(ui, &mut s.extend, "Extend existing drawings when the picture grows"); }
            match actions(ui, &[if s.purpose == Purpose::New { "Create" } else { "Apply" }, "Cancel"]) { Some(0) => done = Some(Then::New), Some(_) => done = Some(Then::Quit), None => {} }
        }
    });
    st.prefs.recent_grid = grid;
    // Kept as it was when it isn't touched: a small window only shows it smaller for a while.
    if stretch.size != size { st.prefs.welcome_size = (stretch.size != usual).then_some(stretch.size.into()) }
    // A click beside the splash screen puts it away, to work on the scene already open.
    if splash && outside && done.is_none() { done = Some(Then::Quit) }
    // Escape in a field only leaves that field.
    if done.is_none() && !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(Key::Escape)) { done = Some(Then::Quit) }
    match done {
        None => st.setup = Some(s),
        Some(Then::New) if s.purpose == Purpose::Edit => { s.apply(&mut st.project); st.view.fit = true }
        Some(Then::New) => st.create(&s),
        Some(Then::Quit) => {}
        Some(t) => { st.proceed(t); if splash && st.untouched() { st.setup = Some(s) } }
    }
}
pub fn ask_layer_size(st: &mut Studio, col: usize) {
    let Some(c) = st.project.columns.get(col).filter(|c| c.clip.is_none()) else { return };
    let Some(l) = st.project.levels.get(&c.level) else { return };
    let [w, h] = l.frame.unwrap_or([st.project.width, st.project.height]);
    st.layer_size = Some(LayerSize { level: c.level, w, h, lock: false, resize: true });
}
fn layer_size(ctx: &egui::Context, st: &mut Studio) {
    let Some(mut a) = st.layer_size.take() else { return };
    let Some(l) = st.project.levels.get(&a.level) else { return };
    let (name, vector, cam) = (l.name.clone(), l.kind == crate::model::LevelKind::Vector, [st.project.width, st.project.height]);
    let mut hit = None;
    modal(ctx, "layer size", 470.0, |ui| {
        heading(ui, &ic::IMAGE_DATA, &format!("Aspect ratio of “{name}”"), "Size of the canvas this layer's drawings are made on.");
        caption(ui, "Ratio");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
            // The long side stays the camera's.
            let long = cam[0].max(cam[1]) as f32;
            if chip(ui, "Camera", [a.w, a.h] == cam) { (a.w, a.h) = (cam[0], cam[1]) }
            for (t, r) in [("16:9", 16.0 / 9.0), ("4:3", 4.0 / 3.0), ("3:2", 1.5), ("1:1", 1.0), ("2.39:1", 2.39), ("9:16", 9.0 / 16.0), ("A4", 1.0 / 1.414)] {
                let (w, h) = if r >= 1.0 { (long, long / r) } else { (long * r, long) };
                let (w, h) = (w.round() as u32, h.round() as u32);
                if chip(ui, t, (a.w, a.h) == (w, h)) { (a.w, a.h) = (w, h) }
            }
        });
        size_row(ui, &mut a.w, &mut a.h, &mut a.lock, 7680, "");
        if vector { ui.weak("Vector drawings have no edges: the frame is shown as a guide."); }
        else { crate::widgets::check(ui, &mut a.resize, "Resize the existing drawings (centred, cropped or extended)"); }
        hit = actions(ui, &["Apply", "Cancel"]);
    });
    if ctx.input(|i| i.key_pressed(Key::Escape)) && !ctx.wants_keyboard_input() { hit = Some(1) }
    match hit {
        Some(0) => {
            let Some(l) = st.project.levels.get_mut(&a.level) else { return };
            l.frame = ([a.w, a.h] != cam).then_some([a.w, a.h]);
            if a.resize { for d in l.drawings.values_mut() { refit(d, a.w, a.h, false) } }
        }
        Some(_) => {}
        None => st.layer_size = Some(a),
    }
}
/// One recent scene: its picture, name, frame rate and date. Read once per file version.
fn recent_info(ui: &Ui, path: &std::path::Path) -> (Option<egui::TextureHandle>, String, String) {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let key = Id::new(("recent", path, modified));
    let entry: Option<(Option<egui::TextureHandle>, String, String)> = ui.data(|d| d.get_temp(key));
    let (tex, name, line) = entry.unwrap_or_else(|| {
        let file = path.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let peek = crate::io::peek(path).ok();
        let tex = peek.as_ref().and_then(|k| k.png.as_ref()).and_then(|d| tiny_skia::Pixmap::decode_png(d).ok())
            .map(|pm| ui.ctx().load_texture("recent", crate::render::image(&pm), egui::TextureOptions::LINEAR));
        let fps = peek.as_ref().map_or(String::new(), |k| format!("{} fps", (k.fps * 100.0).round() / 100.0));
        let date = modified.map_or(String::new(), when);
        let line = [fps, date].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  ");
        // The file's name is the one people gave it; the scene keeps the name it had then.
        let name = if file.is_empty() { peek.map(|k| k.name).unwrap_or_default() } else { file };
        let e = (tex, name, line);
        ui.data_mut(|d| d.insert_temp(key, e.clone()));
        e
    });
    (tex, name, line)
}
/// The picture of a scene, covering `pic` and cropped in the middle, whatever the scene's shape.
fn recent_picture(ui: &mut Ui, tex: &Option<egui::TextureHandle>, pic: Rect, round: f32) {
    match tex {
        Some(t) => {
            let s = t.size_vec2();
            let k = (pic.width() / s.x).max(pic.height() / s.y);
            let (u, v) = (pic.width() / (s.x * k), pic.height() / (s.y * k));
            let uv = Rect::from_center_size(pos2(0.5, 0.5), vec2(u, v));
            egui::Image::from_texture((t.id(), pic.size())).uv(uv).rounding(round).paint_at(ui, pic);
        }
        None => {
            ui.painter().rect_filled(pic, round, theme::sunk());
            icons::paint(ui.painter(), pic.center(), 18.0, &ic::IMAGE, theme::off());
        }
    }
}
/// A recent scene in the grid: a large picture with the name under it.
fn recent_card(ui: &mut Ui, path: &std::path::Path, w: f32) -> bool {
    let (tex, name, line) = recent_info(ui, path);
    let pic_h = (w * 9.0 / 16.0).round();
    let (r, resp) = ui.allocate_exact_size(vec2(w, pic_h + 46.0), Sense::click());
    let p = ui.painter().clone();
    p.rect_filled(r, 12.0, if resp.hovered() { theme::mix(theme::hover(), theme::accent(), 0.18) } else { theme::card() });
    if resp.hovered() { p.rect_stroke(r, 12.0, egui::Stroke::new(1.0_f32, theme::accent_hot())); }
    recent_picture(ui, &tex, Rect::from_min_size(r.min + vec2(5.0, 5.0), vec2(w - 10.0, pic_h - 4.0)), 8.0);
    let clip = p.with_clip_rect(r.shrink(6.0));
    clip.text(pos2(r.min.x + 9.0, r.max.y - 29.0), Align2::LEFT_CENTER, name, FontId::proportional(12.0), theme::text());
    clip.text(pos2(r.min.x + 9.0, r.max.y - 13.0), Align2::LEFT_CENTER, line, FontId::proportional(10.0), theme::dim());
    resp.on_hover_text(path.display().to_string()).clicked()
}
/// A recent scene in the list: a small picture, the name and the details beside it.
fn recent_entry(ui: &mut Ui, path: &std::path::Path) -> bool {
    let (tex, name, line) = recent_info(ui, path);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(r, 12.0, if resp.hovered() { theme::mix(theme::hover(), theme::accent(), 0.18) } else { theme::card() });
    if resp.hovered() { p.rect_stroke(r, 12.0, egui::Stroke::new(1.0_f32, theme::accent_hot())); }
    let pic = Rect::from_min_size(r.min + vec2(6.0, 6.0), vec2(68.0, 38.0));
    recent_picture(ui, &tex, pic, 8.0);
    let p = ui.painter();
    let text = Rect::from_min_max(pos2(pic.max.x + 10.0, r.min.y), r.max - vec2(8.0, 0.0));
    let clip = p.with_clip_rect(text);
    clip.text(pos2(text.min.x, r.center().y - 8.0), Align2::LEFT_CENTER, name, FontId::proportional(12.5), theme::text());
    clip.text(pos2(text.min.x, r.center().y + 9.0), Align2::LEFT_CENTER, line, FontId::proportional(11.0), theme::dim());
    resp.on_hover_text(path.display().to_string()).clicked()
}
/// Date and time of a file, in local time.
pub fn when(t: std::time::SystemTime) -> String {
    let secs = t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) + offset() * 60;
    let (days, rest) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Civil date from days since 1970 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + (m <= 2) as i64;
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{d} {} {y}, {:02}:{:02}", MONTHS[(m - 1) as usize], rest / 3600, rest % 3600 / 60)
}
/// Minutes to add to UTC for local time.
fn offset() -> i64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        // SAFETY: the structure is plain data, filled in by the call.
        let mut z: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
        let r = unsafe { GetTimeZoneInformation(&mut z) };
        let bias = z.Bias + if r == 2 { z.DaylightBias } else { z.StandardBias };
        if r != u32::MAX { return -bias as i64 }
    }
    #[cfg(not(windows))]
    {
        // Asked once: `date` says it as +0200.
        static AWAY: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
        return *AWAY.get_or_init(|| {
            let said = std::process::Command::new("date").arg("+%z").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
            said.parse::<i64>().map_or(0, |n| n / 100 * 60 + n % 100)
        });
    }
    #[cfg(windows)]
    0
}
/// Size of the splash screen without its margins, until it is resized: the width of the card, and the
/// height of its two panes.
pub const SPLASH: egui::Vec2 = vec2(980.0, 600.0);
/// The least it can be made.
pub const SPLASH_LEAST: egui::Vec2 = vec2(680.0, 504.0);
/// Height of `form`.
const FORM: f32 = 316.0;

/// A part of the window with its own place, its lines set by hand.
fn child(ui: &mut Ui, r: Rect) -> Ui {
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::top_down(egui::Align::Min)));
    c.spacing_mut().item_spacing = vec2(0.0, 0.0);
    c
}
/// The next line of a pane, all its width.
fn band(ui: &mut Ui, h: f32) -> Rect { ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover()).0 }
/// `n` places side by side in a line.
fn split(r: Rect, n: usize) -> impl Iterator<Item = Rect> {
    let w = (r.width() - 4.0 * (n - 1) as f32) / n as f32;
    (0..n).map(move |i| Rect::from_min_size(pos2(r.min.x + i as f32 * (w + 4.0), r.min.y), vec2(w, r.height())))
}
/// A button filling `r`. `main` stands out like the one chosen.
fn cell(ui: &Ui, r: Rect, name: &str, on: bool) -> egui::Response {
    let resp = ui.interact(r, ui.id().with(("cell", name)), Sense::click());
    let fill = match (on, resp.hovered()) { (true, _) => theme::accent(), (_, true) => theme::hover(), _ => theme::card() };
    ui.painter().rect_filled(r, 9.0, fill);
    resp
}
fn cell_text(ui: &Ui, r: Rect, text: &str, on: bool) -> bool {
    let resp = cell(ui, r, text, on);
    ui.painter().text(r.center(), Align2::CENTER_CENTER, text, FontId::proportional(12.0), if on { theme::on_accent() } else { theme::text() });
    resp.clicked()
}
/// The left pane: the app's name, a sheet with the shape of the new scene, its settings, Create.
fn new_scene(ui: &mut Ui, s: &mut Setup) -> bool {
    let all = ui.max_rect();
    art(ui, Rect::from_min_size(all.min, vec2(all.width(), 40.0)));
    let create = Rect::from_min_max(pos2(all.min.x, all.max.y - 40.0), all.max);
    let settings = Rect::from_min_max(pos2(all.min.x, create.min.y - 14.0 - FORM), pos2(all.max.x, create.min.y - 14.0));
    // The sheet gives way on a small window, so that the rest stays on it.
    let room = Rect::from_min_max(pos2(all.min.x, all.min.y + 54.0), pos2(all.max.x, settings.min.y - 14.0));
    if room.height() > 24.0 {
        let (w, h) = (s.w.max(1) as f32, s.h.max(1) as f32);
        let k = (room.width() / w).min(room.height().min(170.0) / h);
        let ease = |name: &str, v: f32| ui.ctx().animate_value_with_time(ui.id().with(name), v, 0.14);
        let sheet = vec2(ease("sheet w", (w * k).max(3.0)), ease("sheet h", (h * k).max(3.0))).min(room.size());
        ui.painter().rect_filled(Rect::from_center_size(room.center(), sheet), 4.0, Color32::WHITE);
    }
    form(&mut child(ui, settings), s);
    let resp = ui.interact(create, ui.id().with("create"), Sense::click());
    ui.painter().rect_filled(create, 11.0, if resp.hovered() { theme::accent_hot() } else { theme::accent() });
    ui.painter().text(create.center(), Align2::CENTER_CENTER, "Create", FontId::proportional(13.5), theme::on_accent());
    resp.clicked()
}
/// Without capitals or accents, to find a name however it is typed.
fn plain(t: &str) -> String {
    t.to_lowercase().chars().map(|c| match c {
        'à' | 'â' | 'ä' | 'á' | 'ã' => 'a', 'é' | 'è' | 'ê' | 'ë' => 'e', 'î' | 'ï' | 'í' => 'i', 'ô' | 'ö' | 'ó' | 'õ' => 'o',
        'ù' | 'û' | 'ü' | 'ú' => 'u', 'ç' => 'c', 'ñ' => 'n', _ => c,
    }).collect()
}
/// The right pane: the recent scenes, a search among them, and a file to open.
fn recent_scenes(ui: &mut Ui, recent: &[PathBuf], grid: &mut bool) -> Option<Then> {
    let mut done = None;
    let all = ui.max_rect();
    let head = Rect::from_min_size(all.min, vec2(all.width(), 40.0));
    let key = Id::new("recent search");
    let mut find: String = ui.data(|d| d.get_temp(key)).unwrap_or_default();
    let t = ui.painter().text(head.left_center(), Align2::LEFT_CENTER, "Recent", FontId::proportional(15.0), theme::strong());
    let open = Rect::from_center_size(pos2(head.max.x - 36.0, head.center().y), vec2(72.0, 30.0));
    if cell_text(ui, open, "Open…", false) { done = Some(Then::Open(None)) }
    if recent.is_empty() {
        let r = Rect::from_min_max(pos2(all.min.x, head.max.y + 14.0), all.max);
        ui.painter().rect_filled(r, 13.0, theme::sunk());
        ui.painter().text(r.center() - vec2(0.0, 11.0), Align2::CENTER_CENTER, "No scenes yet", FontId::proportional(15.0), theme::strong());
        ui.painter().text(r.center() + vec2(0.0, 11.0), Align2::CENTER_CENTER, "Scenes you save or open appear here.", FontId::proportional(12.0), theme::dim());
        return done;
    }
    ui.painter().text(pos2(t.max.x + 8.0, head.center().y + 1.0), Align2::LEFT_CENTER, recent.len().to_string(), FontId::proportional(12.0), theme::dim());
    let views = Rect::from_min_size(pos2(open.min.x - 64.0, head.center().y - 13.0), vec2(56.0, 26.0));
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(views).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        icons::choice(ui, grid, true, &ic::GRID, "Show as a grid");
        icons::choice(ui, grid, false, &ic::COLLAPSEMENU, "Show as a list");
    });
    let w = (views.min.x - t.max.x - 50.0).clamp(60.0, 180.0);
    let field = Rect::from_min_size(pos2(views.min.x - 10.0 - w, head.center().y - 14.0), vec2(w, 28.0));
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(field).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
        ui.add(egui::TextEdit::singleline(&mut find).id(key.with("field")).margin(vec2(10.0, 5.0)).hint_text("Search").desired_width(w - 20.0));
    });
    let list = Rect::from_min_max(pos2(all.min.x, head.max.y + 14.0), all.max);
    let mut ui = child(ui, list);
    let ui = &mut ui;
    let wanted = plain(find.trim());
    let found: Vec<&PathBuf> = recent.iter().filter(|p| wanted.is_empty() || p.file_stem().is_some_and(|n| plain(&n.to_string_lossy()).contains(&wanted))).collect();
    egui::ScrollArea::vertical().id_salt("recent").max_height(list.height()).auto_shrink([false, false]).show_list(ui, |ui| {
        ui.spacing_mut().item_spacing = if *grid { vec2(10.0, 10.0) } else { vec2(8.0, 4.0) };
        if *grid {
            // More pictures side by side on a wider card, rather than larger ones.
            let n = ((ui.available_width() + 10.0) / 185.0).floor().max(1.0);
            let w = ((ui.available_width() - 10.0 * (n - 1.0)) / n).floor();
            for row in found.chunks(n as usize) {
                ui.horizontal_top(|ui| for p in row { if recent_card(ui, p, w) { done = Some(Then::Open(Some(p.to_path_buf()))) } });
            }
        } else {
            for p in &found { if recent_entry(ui, p) { done = Some(Then::Open(Some(p.to_path_buf()))) } }
        }
        if found.is_empty() { ui.weak("No recent scene has this name."); }
    });
    ui.data_mut(|d| d.insert_temp(key, find));
    done
}
/// The logo, the app's name and its version.
fn art(ui: &Ui, r: Rect) {
    let at = Rect::from_min_size(r.min, vec2(40.0, 40.0));
    if let Some(t) = crate::logo::texture(ui.ctx(), 40.0) { egui::Image::from_texture((t.id(), at.size())).paint_at(ui, ui.painter().round_rect_to_pixels(at)) }
    let x = at.max.x + 12.0;
    ui.painter().text(pos2(x, r.center().y + 3.0), Align2::LEFT_BOTTOM, "AniNim", FontId::proportional(18.0), theme::strong());
    ui.painter().text(pos2(x, r.center().y + 4.0), Align2::LEFT_TOP, concat!("v", env!("CARGO_PKG_VERSION")), FontId::proportional(11.5), theme::dim());
}
/// Size, frame rate and colours of a new scene. Always `FORM` tall.
fn form(ui: &mut Ui, s: &mut Setup) {
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    let label = |ui: &Ui, r: Rect, t: &str| { ui.painter().text(r.left_center(), Align2::LEFT_CENTER, t, FontId::proportional(12.0), theme::dim()); };
    let preset = PRESETS.iter().any(|&(_, w, h)| (s.w.max(s.h), s.w.min(s.h)) == (w, h));
    let own = s.own || !preset;
    // The size, in one place.
    let r = band(ui, 16.0);
    label(ui, r, "Size in pixels");
    ui.painter().text(r.right_center(), Align2::RIGHT_CENTER, ratio(s.w, s.h), FontId::proportional(12.0), theme::dim());
    ui.add_space(6.0);
    let r = band(ui, 34.0);
    let w = ((r.width() - 100.0) / 2.0).floor();
    let mut fields = vec![];
    for (i, v) in [&mut s.w, &mut s.h].into_iter().enumerate() {
        let at = Rect::from_min_size(pos2(r.min.x + i as f32 * (w + 18.0), r.min.y), vec2(w, 34.0));
        fields.push(ui.put(at, egui::DragValue::new(v).range(16..=7680)).on_hover_text(if i == 0 { "Width" } else { "Height" }));
        if own { ui.painter().rect_stroke(at, 8.0, egui::Stroke::new(1.2_f32, theme::accent())); }
    }
    ui.painter().text(pos2(r.min.x + w + 9.0, r.center().y), Align2::CENTER_CENTER, "×", FontId::proportional(13.0), theme::dim());
    if fields.iter().any(|f| f.changed()) { s.own = true }
    if s.w != s.h { s.tall = s.w < s.h }
    for (i, tip) in ["Landscape", "Portrait"].into_iter().enumerate() {
        let at = Rect::from_min_size(pos2(r.max.x - 72.0 + i as f32 * 38.0, r.min.y), vec2(34.0, 34.0));
        let on = s.tall == (i == 1);
        let resp = cell(ui, at, tip, on).on_hover_text(tip);
        let shape = if i == 1 { vec2(10.0, 16.0) } else { vec2(16.0, 10.0) };
        ui.painter().rect_stroke(Rect::from_center_size(at.center(), shape), 2.5, egui::Stroke::new(1.6_f32, if on { theme::on_accent() } else { theme::text() }));
        if resp.clicked() && !on { s.tall = i == 1; (s.w, s.h) = (s.h, s.w) }
    }
    ui.add_space(12.0);
    // The usual sizes, turned the way the scene is.
    for (i, row) in PRESETS.chunks(2).enumerate() {
        let r = band(ui, 30.0);
        for (at, &(name, w, h)) in split(r, 2).zip(row) {
            let on = !own && (s.w.max(s.h), s.w.min(s.h)) == (w, h);
            if cell_text(ui, at, name, on) { (s.w, s.h) = if s.tall { (h, w) } else { (w, h) }; s.own = false }
        }
        if row.len() == 2 { ui.add_space(4.0); continue }
        // Not one more preset: an outline, which leads to the two fields.
        let at = split(r, 2).nth(1).unwrap();
        let resp = ui.interact(at, ui.id().with("custom"), Sense::click()).on_hover_text("Type a width and a height");
        if own { ui.painter().rect_filled(at, 9.0, theme::accent()) }
        else { ui.painter().rect(at.shrink(0.6), 9.0, if resp.hovered() { theme::hover() } else { Color32::TRANSPARENT }, egui::Stroke::new(1.2_f32, theme::outline())) };
        ui.painter().text(at.center(), Align2::CENTER_CENTER, "Custom", FontId::proportional(12.0), if own { theme::on_accent() } else { theme::text() });
        if resp.clicked() {
            s.own = true;
            // The whole number selected, as a click on the field does.
            use egui::text::{CCursor, CCursorRange};
            let id = fields[0].id;
            let mut edit = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            edit.cursor.set_char_range(Some(CCursorRange::two(CCursor::default(), CCursor::new(s.w.to_string().len()))));
            edit.store(ui.ctx(), id);
            fields[0].request_focus();
        }
    }
    ui.add_space(12.0);
    let r = band(ui, 26.0);
    label(ui, r, "Frames per second");
    ui.put(Rect::from_min_max(pos2(r.max.x - 60.0, r.min.y), r.max), egui::DragValue::new(&mut s.fps).range(1.0..=120.0).max_decimals(3));
    ui.add_space(6.0);
    let r = band(ui, 30.0);
    for (at, f) in split(r, 6).zip([12.0, 24.0, 25.0, 30.0, 50.0, 60.0]) { if cell_text(ui, at, &format!("{f}"), s.fps == f) { s.fps = f } }
    ui.add_space(12.0);
    let r = band(ui, 30.0);
    label(ui, r, "Color profile");
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
        egui::ComboBox::from_id_salt("profile").width(116.0).selected_text(s.profile.name()).show_ui(ui, |ui| {
            for p in Profile::ALL { ui.selectable_value(&mut s.profile, p, p.name()).on_hover_text(p.hint()); }
        }).response.on_hover_text(s.profile.hint());
    });
}
/// Presets behind a fold, for documents that already have their own size.
fn presets_folded(ui: &mut Ui, s: &mut Setup) {
    ui.add_space(2.0);
    widgets::sub(ui, "Size presets", |ui| presets(ui, s));
}
fn presets(ui: &mut Ui, s: &mut Setup) {
    let w = ((ui.available_width() - 3.0 * 5.0) / 4.0).floor();
    for row in PRESETS.chunks(4) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            for (name, pw, ph) in row {
                let (r, resp) = ui.allocate_exact_size(vec2(w, 36.0), Sense::click());
                let on = (s.w, s.h) == (*pw, *ph);
                ui.painter().rect_filled(r, 9.0, if on { theme::accent() } else if resp.hovered() { theme::hover() } else { theme::card() });
                let c = if on { theme::on_accent() } else { theme::text() };
                let k = (17.0 / *pw as f32).min(15.0 / *ph as f32);
                ui.painter().rect_stroke(Rect::from_center_size(r.left_center() + vec2(15.0, 0.0), vec2(*pw as f32 * k, *ph as f32 * k)), 2.0, egui::Stroke::new(1.2_f32, c));
                let p = ui.painter_at(r);
                p.text(r.left_center() + vec2(29.0, -6.5), Align2::LEFT_CENTER, name, FontId::proportional(11.0), c);
                p.text(r.left_center() + vec2(29.0, 7.0), Align2::LEFT_CENTER, format!("{pw}×{ph}"), FontId::proportional(9.5), if on { c } else { theme::dim() });
                if resp.clicked() { (s.w, s.h) = (*pw, *ph) }
            }
        });
    }
}
/// Size, frame rate and colours typed in.
fn custom(ui: &mut Ui, s: &mut Setup) {
    if s.purpose == Purpose::Edit { caption(ui, "Picture") }
    size_row(ui, &mut s.w, &mut s.h, &mut s.lock, 7680, "Aspect ratio ");
    ui.add_space(4.0);
    caption(ui, "Frame rate");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        for f in [12.0, 24.0, 25.0, 30.0, 50.0, 60.0] { if chip(ui, &format!("{f}"), s.fps == f) { s.fps = f } }
        ui.add_sized([74.0, 26.0], egui::DragValue::new(&mut s.fps).range(1.0..=120.0).max_decimals(3).suffix(" fps"));
    });
    ui.add_space(4.0);
    caption(ui, "Color profile");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        for p in Profile::ALL { if chip(ui, p.name(), s.profile == p) { s.profile = p } }
    });
    ui.add(egui::Label::new(egui::RichText::new(s.profile.hint()).size(11.5).color(theme::dim())).wrap());
    ui.add_space(4.0);
    crate::widgets::check(ui, &mut s.clear, "Transparent background");
}

// ---------------------------------------------------------------- Apply Video

pub fn ask_apply(st: &mut Studio, col: usize) {
    let fps = st.project.fps;
    let Some((c, obj)) = st.project.columns.get(col).and_then(|c| Some((c.clip.clone()?, c.obj))) else { return };
    st.stop();
    st.apply = Some(Apply { obj, from: c.start, to: c.start + c.len(fps) - 1, every: 1 });
}
fn apply_dialog(ctx: &egui::Context, st: &mut Studio) {
    let Some(mut a) = st.apply.take() else { return };
    let Some(col) = st.project.column_of(a.obj) else { return };
    let Some(clip) = st.project.columns[col].clip.clone() else { return };
    let (lo, hi) = (clip.start, clip.start + clip.len(st.project.fps) - 1);
    let mut hit = None;
    modal(ctx, "apply", 440.0, |ui| {
        heading(ui, &ic::FILE_MOVIE, "Apply Video", &format!("Turns “{}” into drawings you can edit frame by frame.", st.project.name_of(a.obj)));
        let (mut x, mut y) = (a.from + 1, a.to + 1);
        widgets::row(ui, "First frame", None, |ui| ui.add_sized([74.0, 24.0], egui::DragValue::new(&mut x).range(lo + 1..=y)));
        widgets::row(ui, "Last frame", None, |ui| ui.add_sized([74.0, 24.0], egui::DragValue::new(&mut y).range(x..=hi + 1)));
        (a.from, a.to) = (x - 1, y - 1);
        widgets::row(ui, "Draw on", None, |ui| { ui.spacing_mut().item_spacing.x = 5.0; for n in [4, 3, 2, 1] { if chip(ui, &format!("{n}s"), a.every == n) { a.every = n } } });
        let n = (a.to - a.from) / a.every + 1;
        let mb = n as f64 * st.project.width as f64 * st.project.height as f64 * 4.0 / 1048576.0;
        let size = if mb > 1024.0 { format!("{:.1} GB", mb / 1024.0) } else { format!("{mb:.0} MB") };
        let heavy = mb > 3000.0;
        ui.label(egui::RichText::new(format!("{n} drawings, up to {size} of memory.{}", if heavy { " Consider a shorter range or drawing on 2s." } else { "" })).color(if heavy { theme::select() } else { theme::dim() }));
        if (a.from, a.to) != (lo, hi) { ui.weak("The rest of the clip is removed."); }
        hit = actions(ui, &["Apply Video", "Cancel"]);
    });
    if ctx.input(|i| i.key_pressed(Key::Escape)) && !ctx.wants_keyboard_input() { hit = Some(1) }
    match hit {
        Some(0) => st.apply_job = media::apply(&st.project, col, a.from, a.to, a.every, ctx.clone()),
        Some(_) => {}
        None => st.apply = Some(a),
    }
}
fn left_out(ctx: &egui::Context, st: &mut Studio) {
    let Some(list) = &st.left_out else { return };
    let mut done = false;
    modal(ctx, "left out", 520.0, |ui| {
        heading(ui, &ic::FILE_FOLDER, "Scene imported", "Save it to keep it as an AniNim scene. The original file is not changed. Some things could not be kept:");
        egui::ScrollArea::vertical().max_height(260.0).show_list(ui, |ui| for l in list {
            ui.horizontal_top(|ui| { ui.label("•"); ui.add(egui::Label::new(l).wrap()); });
        });
        done = actions(ui, &["OK"]).is_some();
    });
    if done || ctx.input(|i| i.key_pressed(Key::Escape) || i.key_pressed(Key::Enter)) { st.left_out = None }
}
fn applying(ctx: &egui::Context, st: &mut Studio) {
    let Some(job) = st.apply_job.take() else { return };
    let n = job.done.load(Ordering::Relaxed);
    modal(ctx, "applying", 400.0, |ui| {
        heading(ui, &ic::FILE_MOVIE, "Applying video", &format!("{n} of {} frames", job.total));
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
        ui.painter().rect_filled(r, 4.0, theme::widget());
        ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width() * n as f32 / job.total.max(1) as f32, 8.0)), 4.0, theme::accent());
        ui.add_space(8.0);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), egui::Layout::right_to_left(egui::Align::Center), |ui| if action(ui, "Cancel", false) { job.cancel.store(true, Ordering::Relaxed) });
    });
    ctx.request_repaint_after(std::time::Duration::from_millis(60));
    let r = job.result.lock().ok().and_then(|mut r| r.take());
    match r {
        None => st.apply_job = Some(job),
        Some(Ok(list)) => {
            st.status = format!("{} drawings ready to edit", list.len());
            media::finish(&mut st.project, job.obj, list);
            if let Some(c) = st.project.column_of(job.obj) { st.select_column(c) }
        }
        Some(Err(e)) => st.status = format!("Apply Video: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::LevelKind;
    #[test]
    fn growing_the_document_keeps_drawings_in_place() {
        let mut p = Project::new();
        (p.width, p.height) = (8, 8);
        let t = p.add_column(LevelKind::Toonz);
        p.ensure_drawing(t, 0, false).unwrap().edit_toonz().unwrap().px[3 * 8 + 2] = crate::raster_tools::pack(1, 0, 0);
        p.ensure_drawing(0, 0, false).unwrap().edit_raster().unwrap().px[(5 * 8 + 4) * 4 + 3] = 255;
        let s = Setup { w: 16, h: 16, fps: 30.0, profile: Profile::Linear, ..Setup::of(&p, Purpose::Edit) };
        s.apply(&mut p);
        assert_eq!((p.width, p.height, p.fps, p.profile), (16, 16, 30.0, Profile::Linear));
        assert_eq!(p.background, [255; 4]);
        let s = Setup { clear: true, ..Setup::of(&p, Purpose::Edit) };
        s.apply(&mut p);
        assert!(p.background == [255, 255, 255, 0] && Setup::of(&p, Purpose::Edit).clear);
        // Left out of the picture, back on its paper where the file keeps no transparency.
        assert_eq!(crate::render::render_out(&p, 5, 1.0, false).pixel(0, 0).unwrap().alpha(), 255);
        assert_eq!(crate::render::render_out(&p, 5, 1.0, true).pixel(0, 0).unwrap().alpha(), 0);
        match p.drawing(0, 0).unwrap() { Drawing::Raster(r) => assert!(r.w == 16 && r.px[((5 + 4) * 16 + 4 + 4) * 4 + 3] == 255), _ => panic!() }
        match p.drawing(t, 0).unwrap() { Drawing::Toonz(c) => assert_eq!(c.px[(3 + 4) * 16 + 2 + 4], crate::raster_tools::pack(1, 0, 0)), _ => panic!() }
    }
    #[test]
    fn a_layer_gets_its_own_canvas() {
        let mut p = Project::new();
        (p.width, p.height) = (8, 8);
        p.ensure_drawing(0, 0, false).unwrap().edit_raster().unwrap().px[(4 * 8 + 4) * 4 + 3] = 255;
        let lv = p.columns[0].level;
        let l = p.levels.get_mut(&lv).unwrap();
        l.frame = Some([4, 12]);
        for d in l.drawings.values_mut() { refit(d, 4, 12, false) }
        match p.drawing(0, 0).unwrap() { Drawing::Raster(r) => assert!(r.w == 4 && r.h == 12 && r.px[((4 + 2) * 4 + 2) * 4 + 3] == 255, "cropped and centred"), _ => panic!() }
        let n = p.new_drawing(0, 3).unwrap();
        match &p.levels[&lv].drawings[&n] { Drawing::Raster(r) => assert_eq!((r.w, r.h), (4, 12), "new drawings use it"), _ => panic!() }
        let q: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(q.levels[&lv].frame, Some([4, 12]));
    }
    #[test]
    fn dates_read_in_full() {
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_798_761_600 - offset() as u64 * 60 + 3 * 3600 + 7 * 60);
        assert_eq!(when(t), "1 Jan 2027, 03:07");
    }
    #[test]
    fn ratios_read_well() {
        for (w, h, t) in [(1920, 1080, "16:9"), (1080, 1080, "1:1"), (1080, 1920, "9:16"), (1920, 804, "2.39:1")] { assert_eq!(ratio(w, h), t) }
    }
}

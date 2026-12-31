//! Xsheet (vertical) and Timeline (horizontal): one widget, two orientations.
use crate::app::Studio;
use crate::widgets::List;
use crate::loop_tool::{self, Slot, STOP};
use crate::model::*;
use crate::node_fx::QUICK;
use crate::icon_data as ic;
use crate::groups::Item;
use crate::{icons, repeat};
use crate::theme;
use std::collections::BTreeSet;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, PointerButton, Pos2, Rect, Sense, Stroke, Ui};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Sel {
    /// The column the selection started in, and the one it reaches to: it spans every column
    /// between, frames `a` to `b` of each.
    pub col: usize, pub to: usize, pub a: usize, pub b: usize,
}
impl Sel {
    pub fn cols(&self) -> std::ops::RangeInclusive<usize> { self.col.min(self.to)..=self.col.max(self.to) }
    pub fn has(&self, c: usize, f: usize) -> bool { self.cols().contains(&c) && (self.a..=self.b).contains(&f) }
    pub fn single(&self) -> bool { self.col == self.to }
}
/// Run a one-column operation on each column of the selection in turn, then select the whole
/// span again (as long as the longest result).
fn each_col(st: &mut Studio, mut f: impl FnMut(&mut Studio)) {
    let Some(s) = st.sheet.sel.filter(|s| !s.single()) else { return f(st) };
    let (mut a, mut b) = (usize::MAX, 0);
    let n = st.project.columns.len();
    for c in s.cols().filter(|c| *c < n) {
        st.sheet.sel = Some(Sel { col: c, to: c, a: s.a, b: s.b });
        f(st);
        if let Some(n) = st.sheet.sel { (a, b) = (a.min(n.a), b.max(n.b)) }
    }
    st.sheet.sel = Some(if a == usize::MAX { s } else { Sel { a, b, ..s } });
}

#[derive(Clone, Copy, PartialEq)]
enum Drag { Select { col: usize, from: usize }, LoopEdge { col: usize, lp: usize, grip: Grip }, Scrub,
    /// Stretch the exposure of the selection's last drawing.
    Expose { col: usize, at: usize },
    /// Move the selected cells (Alt+drag).
    Move { col: usize, grab: usize, len: usize },
    /// Pressed on something selected: becomes a move when held, a click when released.
    Hold { t0: f64, at: Pos2, col: usize, frame: usize, key: bool, was: bool },
    /// Moving the selected keys (and cells) after a long press.
    /// The cells can change column: `from` is the column they come from.
    Carry { grab: usize, from: Option<usize> },
    /// Moving a video along the timeline.
    Clip { col: usize, grab: usize, start: usize } }

/// What a loop is grabbed by: either end of its source frames, or the end of its repetitions.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Grip { Start, End, Repeat }
/// How far from a loop's edge, in points, it can be grabbed.
const GRIP_REACH: f32 = 6.0;

/// Time a selected key or frame must be held before it can be dragged.
pub const LONG_PRESS: f64 = 0.22;
/// Pointer travel, in points, that turns a press on selected frames into a move.
const DRAG_START: f32 = 3.5;
/// State before a move, so every update restarts from it and Escape is exact.
struct Snap { channels: Vec<(u32, Vec<crate::curve::Channel>)>, keys: BTreeSet<(u32, i32)>, cells: Option<Vec<(usize, Vec<Option<u32>>, usize, usize)>>, sel: Option<Sel>, frame: usize,
    /// Every column's cells and every level's drawings: a move to another column changes both.
    all: Vec<Vec<Option<u32>>>, levels: Vec<(u32, std::collections::BTreeMap<u32, Drawing>)>, col: usize }

pub struct Sheet {
    pub sel: Option<Sel>,
    pub loop_open: Option<(usize, usize)>,
    /// Loops made together on several layers: their settings stay linked while the first is open.
    pub loop_group: Vec<(usize, usize)>,
    pub cell_w: f32,
    /// Copied cells, one run per column.
    clip: Vec<Option<Run>>,
    /// What was copied last, and whether the system's clipboard has yet to hear of it.
    pub last: Held,
    pub copied: bool,
    drag: Option<Drag>,
    /// Selected keyframes: object and frame.
    pub keys: BTreeSet<(u32, i32)>,
    snap: Option<Snap>,
    menu_frame: usize,
    /// Frame number right-clicked.
    ruler_frame: usize,
    pub pick_exposure: Option<Pos2>,
    /// Layers selected together with the active one (and pegs or cameras, from the Stage panel).
    pub layers: BTreeSet<u32>,
    /// The order they were picked in, the latest last.
    pub picked: Vec<u32>,
    /// Layer being renamed, its text, and whether the field still needs the focus.
    pub rename: Option<(u32, String, bool)>,
    /// Where dragged layers were dropped: what moves, its place among the layers, and in which group.
    layer_drop: Option<(u32, usize, Option<u32>)>,
    /// State being painted over the onion skin dots.
    onion_paint: Option<bool>,
    /// The window with the opacities of the onion skin is open: where it was asked for.
    pub onion_open: Option<Pos2>,
    /// Middle-button panning in progress, in the Timeline (true) or the Xsheet.
    panning: Option<bool>,
    /// The pan started over the layer list: it only scrolls through the layers.
    pan_rows: bool,
    /// Ctrl + middle drag over the frames of a Timeline: they zoom about where it began.
    zooming: Option<Zooming>,
    /// Where the first frame of the Timeline is on the screen.
    origin: f32,
    /// Frames reached by scrolling or panning: the sheet keeps growing ahead of the view.
    reach: usize,
    /// The last click was on a layer or group header: Delete removes layers, not frames.
    pub layer_focus: bool,
    /// The pointer is over the layer list: Ctrl + C, X, V and D are about layers, not frames.
    pub over_layers: bool,
    pub layer_clip: crate::layer_clip::Clip,
    /// Where a Shift click counts from: the last layer picked without Shift.
    anchor: Option<u32>,
}
/// The Timeline being zoomed, and the point held still: its place on screen and the frame under it.
#[derive(Clone, Copy)]
struct Zooming { of: egui::Id, x: f32, frame: f32 }
/// A layer or a group being dragged.
struct LayerDrag(u32);
impl Sheet {
    /// Something was copied: Ctrl + V is about it from now on.
    pub fn held(&mut self, h: Held) { (self.last, self.copied) = (h, true) }
}
impl Default for Sheet {
    fn default() -> Self { Self { sel: None, loop_open: None, loop_group: vec![], cell_w: 16.0, clip: vec![], last: Held::Cells, copied: false, drag: None, keys: BTreeSet::new(), snap: None, menu_frame: 0, ruler_frame: 0, pick_exposure: None, layers: BTreeSet::new(), picked: vec![], rename: None, layer_drop: None, onion_paint: None, onion_open: None, panning: None, pan_rows: false, zooming: None, origin: 0.0, reach: 0, layer_focus: false, over_layers: false, layer_clip: Default::default(), anchor: None } }
}

const ROW: f32 = 32.0;
/// Frame numbers, then the onion skin lane.
const RULER: f32 = 44.0;
const LANE: f32 = 20.0;
/// Room before frame 1 for the playhead tag and the onion skin handle.
const LEAD: f32 = 20.0;
const X_COL: f32 = 128.0;
const X_HEAD: f32 = 98.0;
const X_NUM: f32 = 64.0;
const X_LEAD: f32 = 4.0;
/// The name's band at the top of a header of the Xsheet, and where the two lines under it are centred.
const X_BAND: f32 = 28.0;
const X_LINES: [f32; 2] = [44.0, 75.0];

/// Row index of the camera in cell lookups.
const CAMERA: usize = usize::MAX;
/// Group rows follow from here, by index.
const GROUP: usize = 1 << (usize::BITS * 5 / 8);
/// Nowhere on screen: cells of folded groups.
const AWAY: Rect = Rect { min: Pos2 { x: -2e5, y: -2e5 }, max: Pos2 { x: -2e5 + 1.0, y: -2e5 + 1.0 } };

/// A row of the timeline, or a column of the Xsheet. Sizes are in rows: they shrink while a group folds.
#[derive(Clone, Copy)]
struct Lane { item: Item, depth: usize, at: f32, size: f32 }
/// Layers and groups in display order: from the top down, or from the left with groups first.
fn lanes(ctx: &egui::Context, p: &Project, horizontal: bool) -> Vec<Lane> {
    fn go(ctx: &egui::Context, p: &Project, parent: Option<u32>, depth: usize, size: f32, rev: bool, out: &mut Vec<Lane>) {
        let mut l = p.items(parent);
        if rev { l.reverse() }
        for item in l {
            let at = out.last().map_or(0.0, |l| l.at + l.size);
            out.push(Lane { item, depth, at, size });
            let Item::Group(g) = item else { continue };
            let open = p.group(g).is_some_and(|g| g.open);
            let t = ctx.animate_bool_with_time_and_easing(group_id(g).with("reveal"), open, 0.2, egui::emath::easing::quadratic_in_out);
            if depth < 32 { go(ctx, p, Some(g), depth + 1, size * t, rev, out) }
        }
    }
    let mut v = vec![];
    go(ctx, p, None, 0, 1.0, horizontal, &mut v);
    v
}
fn group_id(g: u32) -> egui::Id { egui::Id::new(("layer group", g)) }
fn row_obj(st: &Studio, c: usize) -> Option<u32> {
    if c == CAMERA { Some(st.project.camera) } else if c >= GROUP { st.project.groups.get(c - GROUP).map(|g| g.obj) } else { st.project.columns.get(c).map(|c| c.obj) }
}
fn pick_row(st: &mut Studio, c: usize) {
    let Some(o) = row_obj(st, c) else { return };
    if c == CAMERA { st.obj = o } else if c >= GROUP { st.select_group(o) } else { st.select_column(c) }
}
/// Corner radius shared by the playhead tag and every cell.
const CORNER: f32 = 8.0;

/// Selection translated to stored cells; virtual frames map to their source.
fn stored(st: &Studio) -> Option<(usize, usize, usize)> {
    let s = st.sheet.sel?;
    let c = st.project.columns.get(s.col).filter(|c| c.clip.is_none())?;
    let (mut a, mut b) = (usize::MAX, 0);
    for f in s.a..=s.b {
        let i = c.slot(f).stored();
        a = a.min(i);
        b = b.max(i);
    }
    Some((s.col, a, b))
}

/// Drawing and exposure tools, directly on the bar. Right-click chooses which ones are shown.
pub fn header(ui: &mut Ui, st: &mut Studio) {
    if icons::btn(ui, &ic::FILE_NEW, "New drawing  (Shift N)").clicked() { repeat::run(st, "New drawing", new_drawing) }
    if icons::btn(ui, &ic::DUPLICATE, "Duplicate drawing  (D)").clicked() { repeat::run(st, "Duplicate drawing", duplicate) }
    icons::toggle(ui, &mut st.create_in_hold, &ic::KEYFRAME_HLT, "Drawing on a held frame creates a new drawing");
    if !st.prefs.hidden_exposure.iter().any(|h| h == LIGHT_TABLE) {
        let mut on = st.view.light_shown();
        let icon = if on { &ic::LIGHT } else { &ic::LIGHT_POINT };
        if icons::toggle(ui, &mut on, icon, "Light table: fade the other layers in the viewer only, while effects are hidden\nRight-click to choose the timeline tools shown").clicked() { st.view.toggle_light() }
    }
    let column = ui.layout().main_dir().is_vertical();
    if column { tool_rule(ui) } else { ui.separator(); }
    for e in &EXPOSURE {
        if st.prefs.hidden_exposure.iter().any(|h| h == e.name) { continue }
        let tip = format!("{}\nRight-click to choose the exposure tools shown", e.name);
        let hit = if e.short.is_empty() { icons::btn(ui, e.icon, &tip).clicked() } else {
            let b = egui::Button::new(e.short).fill(Color32::TRANSPARENT).min_size(vec2(26.0, 24.0));
            // `add_sized` centres the text, which a column would push to the left.
            if column { ui.add_sized([26.0, 24.0], b) } else { ui.add(b) }.on_hover_text(tip).clicked()
        };
        if hit { repeat::run(st, e.name, e.run) }
    }
    if st.prefs.hidden_exposure.len() >= EXPOSURE.len() {
        if !column { ui.weak("Right-click for exposure tools"); }
        else if icons::btn(ui, &ic::THREE_DOTS, "Choose the exposure tools shown").clicked() { st.sheet.pick_exposure = ui.input(|i| i.pointer.interact_pos()) }
    }
    let area = ui.clip_rect();
    if ui.rect_contains_pointer(area) && ui.input(|i| i.pointer.secondary_clicked()) { st.sheet.pick_exposure = ui.input(|i| i.pointer.interact_pos()) }
}
/// Width of a column of tools beside the Xsheet, and of the new layer button over it.
pub const TOOLS: f32 = 36.0;
/// What separates two families of tools standing in a column.
pub fn tool_rule(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(26.0, 9.0), Sense::hover());
    ui.painter().hline(r.shrink2(vec2(4.0, 0.0)).x_range(), r.center().y, Stroke::new(1.0_f32, theme::outline()));
}
pub fn exposure_window(ctx: &egui::Context, st: &mut Studio) {
    let Some(at) = st.sheet.pick_exposure else { return };
    let mut open = true;
    let h = (ctx.screen_rect().height() - 120.0).clamp(160.0, 520.0);
    crate::widgets::by_top(ctx, egui::Id::new("Timeline tools"), None);
    egui::Window::new("Timeline tools").order(egui::Order::Foreground).open(&mut open).collapsible(false).resizable(false)
        .default_pos(at - vec2(0.0, h + 60.0)).constrain(true).show(ctx, |ui| {
        ui.horizontal(|ui| {
            if icons::labeled(ui, &ic::CHECKBOX_HLT, "All").clicked() { st.prefs.hidden_exposure.clear() }
            if icons::labeled(ui, &ic::CHECKBOX_DEHLT, "None").clicked() { st.prefs.hidden_exposure = EXPOSURE.iter().map(|e| e.name.to_string()).chain([LIGHT_TABLE.to_string()]).collect() }
            if icons::labeled(ui, &ic::LOOP_BACK, "Reset").clicked() { st.prefs.hidden_exposure = EXPOSURE_OFF.iter().map(|s| s.to_string()).collect() }
        });
        egui::ScrollArea::vertical().max_height(h - 80.0).show_list(ui, |ui| for (name, icon) in std::iter::once((LIGHT_TABLE, &ic::LIGHT)).chain(EXPOSURE.iter().map(|e| (e.name, e.icon))) {
            let mut on = !st.prefs.hidden_exposure.iter().any(|x| x == name);
            ui.horizontal(|ui| {
                if crate::widgets::check(ui, &mut on, "").changed() { if on { st.prefs.hidden_exposure.retain(|x| x != name) } else { st.prefs.hidden_exposure.push(name.into()) } }
                icons::inline(ui, icon);
                ui.label(name);
            });
        });
    });
    if !open { st.sheet.pick_exposure = None }
}
pub fn add_layer_button(ui: &mut Ui, st: &mut Studio) {
    // Over a column of tools, a tall button with the icon alone.
    let column = ui.layout().main_dir().is_vertical();
    let b = if column { egui::Button::image(icons::image_of(ui, &ic::ADD, 22.0)).rounding(10.0).min_size(vec2(TOOLS, 64.0)) } else { icons::button(ui, &ic::ADD, "Layer") };
    let r = egui::menu::menu_custom_button(ui, b, |ui| {
        let d = st.prefs.layer_kind;
        let label = format!("New layer ({})", d.name());
        let b = icons::button(ui, crate::panels::level_icon(d), &label).frame(false).min_size(vec2(180.0, 26.0));
        if ui.add(b).on_hover_text(format!("Alt N. The type is chosen in Edit > Preferences.\n\n{}", d.about())).clicked() { repeat::add_layer(st, d); ui.close_menu() }
        ui.separator();
        for (k, n) in [(LevelKind::Raster, "Raster level"), (LevelKind::Toonz, "Toonz Raster level"), (LevelKind::Vector, "Toonz Vector level")] {
            let b = icons::button(ui, crate::panels::level_icon(k), n).frame(false).min_size(vec2(180.0, 26.0));
            if ui.add(b).on_hover_text(k.about()).clicked() { repeat::add_layer(st, k); ui.close_menu() }
        }
        ui.separator();
        let b = icons::button(ui, &ic::FILE_FOLDER, "Layer group").frame(false).min_size(vec2(180.0, 26.0));
        if ui.add(b).on_hover_text("Alt G").clicked() { repeat::new_group(st, false); ui.close_menu() }
        let b = icons::button(ui, &ic::FILE_FOLDER, "Group selected layers").frame(false).min_size(vec2(180.0, 26.0));
        if ui.add(b).on_hover_text(crate::shortcuts::shown("Ctrl G")).clicked() { repeat::new_group(st, true); ui.close_menu() }
    }).response;
    if column { r.on_hover_text("New layer or group"); }
}

type Op = fn(&mut Studio);
type Entry = (&'static str, &'static icons::Icon, Op);
/// `short` replaces the icon where a number says more.
struct Expo { name: &'static str, short: &'static str, icon: &'static icons::Icon, run: Op }
const fn expo(name: &'static str, short: &'static str, icon: &'static icons::Icon, run: Op) -> Expo { Expo { name, short, icon, run } }
pub const LIGHT_TABLE: &str = "Light table";
/// Not on the bar until asked for.
pub const EXPOSURE_OFF: [&str; 7] = ["On 4's", "Each 2's", "Each 3's", "Random", "Time stretch x2", "Time stretch /2", "Expose the whole level"];
/// Exposure commands, in the order of Tahoma2D's Cells menu.
static EXPOSURE: [Expo; 18] = [
    expo("Increase step", "", &ic::ADD, |s| restep(s, 1)), expo("Decrease step", "", &ic::REMOVE, |s| restep(s, -1)),
    expo("On 1's (reset step)", "1s", &ic::MOD_LENGTH, |s| step(s, 1)), expo("On 2's", "2s", &ic::MOD_LENGTH, |s| step(s, 2)),
    expo("On 3's", "3s", &ic::MOD_LENGTH, |s| step(s, 3)), expo("On 4's", "4s", &ic::MOD_LENGTH, |s| step(s, 4)),
    expo("Each 2's", "E2", &ic::FILTER, |s| each(s, 2)), expo("Each 3's", "E3", &ic::FILTER, |s| each(s, 3)),
    expo("Reverse", "", &ic::ARROW_LEFTRIGHT, reverse), expo("Swing", "", &ic::MOD_MIRROR, swing), expo("Random", "", &ic::MOD_NOISE, random),
    expo("Roll up", "", &ic::TRIA_UP, |s| roll(s, true)), expo("Roll down", "", &ic::TRIA_DOWN, |s| roll(s, false)),
    expo("Time stretch x2", "x2", &ic::TIME, |s| stretch(s, 2, 1)), expo("Time stretch /2", "/2", &ic::TIME, |s| stretch(s, 1, 2)),
    expo("Fill empty with blank drawings", "", &ic::RENDER_STILL, fill_empty), expo("Expose the whole level", "", &ic::SEQ_SEQUENCER, auto_expose),
    expo(LOOP, "", &ic::FILE_REFRESH, make_loop),
];
/// Looping the selection, last of the exposure tools.
pub const LOOP: &str = "Loop the selected frames (non-destructive, one loop per layer)";
fn cells_menu(ui: &mut Ui, st: &mut Studio) {
    for e in &EXPOSURE { if icons::labeled(ui, e.icon, e.name).clicked() { repeat::run(st, e.name, e.run); ui.close_menu() } }
}

/// Frames the sheet spans: always generous, and growing as the view nears its end, so there is
/// room to pan however short the scene is.
pub const ROOM: usize = 240;
fn span(st: &Studio) -> usize { (st.project.len() + 120).max(ROOM).max(st.sheet.reach) }
/// The view reaches this frame: keep the sheet a good way ahead of it.
fn reached(st: &mut Studio, last_seen: f32) {
    // A view panned absurdly far (or a NaN one) must not ask for billions of frames.
    let f = if last_seen.is_finite() { (last_seen.max(0.0) as usize).min(100_000) } else { 0 };
    if f + 60 > span(st) { st.sheet.reach = f + 180 }
}
/// Cell width within what the zoom buttons allow, whatever a stale or broken state says.
/// The narrowest a frame gets in the timeline.
pub const MIN_CELL: f32 = 12.0;
#[cfg(test)]
impl Sheet { pub fn origin(&self) -> f32 { self.origin } }
fn sane_cells(st: &mut Studio) {
    let w = st.sheet.cell_w;
    st.sheet.cell_w = if w.is_finite() { w.clamp(MIN_CELL, 96.0) } else { 16.0 };
    st.sheet.reach = st.sheet.reach.min(100_180);
}
/// One step of a Ctrl + middle drag over the Timeline: right and up zoom in. Gives how far the
/// frames, seen through `view`, must be scrolled for the point where it began to stay in place.
/// Two fingers on the frames do both: they carry the one between them.
fn zoom_step(ui: &Ui, st: &mut Studio, view: Rect) -> Option<f32> {
    if let Some(n) = st.view.nav.filter(|n| !n.fit && ui.rect_contains_pointer(view)) {
        let frame = (n.middle.x - st.sheet.origin) / st.sheet.cell_w;
        st.sheet.cell_w *= n.zoom;
        sane_cells(st);
        let offset = (LEAD + frame * st.sheet.cell_w - (n.middle.x + n.shift.x - view.min.x)).max(0.0);
        reached(st, (offset + view.width() - LEAD) / st.sheet.cell_w);
        // Scrolled by the offset already; the rows still follow.
        ui.input_mut(|i| i.smooth_scroll_delta.x = 0.0);
        return Some(offset);
    }
    let z = st.sheet.zooming.filter(|z| z.of == ui.id())?;
    let (middle, delta) = ui.input(|i| (i.pointer.middle_down(), i.pointer.delta()));
    if !middle { st.sheet.zooming = None; return None }
    st.sheet.cell_w *= crate::canvas::zoom_drag(delta, st.prefs.zoom_speed);
    sane_cells(st);
    let cw = st.sheet.cell_w;
    let offset = (LEAD + z.frame * cw - (z.x - view.min.x)).max(0.0);
    // Zoomed out, more frames come into view: the sheet is long enough for them at once.
    reached(st, (offset + view.width() - LEAD) / cw);
    ui.ctx().request_repaint();
    Some(offset)
}
pub fn timeline(ui: &mut Ui, st: &mut Studio) {
    sane_cells(st);
    let me = ui.id();
    let full = ui.available_rect_before_wrap();
    // Two sections side by side sharing the same rows: layers, then frames.
    let lw = st.prefs.layers.clamp(120.0, (full.width() * 0.7).max(121.0));
    let head = Rect::from_min_size(full.min, vec2(lw, full.height()));
    let body = Rect::from_min_max(pos2(head.max.x, full.min.y), full.max);
    let zoomed = zoom_step(ui, st, body);
    let frames = span(st);
    let cw = st.sheet.cell_w;
    let rail = lanes(ui.ctx(), &st.project, true);
    let rows = rail.last().map_or(0.0, |l| l.at + l.size);
    let tracks = st.project.sounds.len();
    ui.painter().rect_filled(body, egui::Rounding { ne: OUTER, se: OUTER, nw: 0.0, sw: 0.0 }, theme::frames());
    let mut scroll_y = 0.0;
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(body), |ui| {
        let mut area = egui::ScrollArea::both().id_salt("tl").auto_shrink(false);
        if let Some(x) = zoomed { area = area.horizontal_scroll_offset(x) }
        let out = area.show(ui, |ui| {
            // Half a view of room below the last row, to pan freely however few layers there are.
            let size = vec2(LEAD + frames as f32 * cw, RULER + (rows + (tracks + 1) as f32) * ROW + ui.available_height() * 0.5);
            let (r, resp) = ui.allocate_exact_size(size.max(ui.available_size()), Sense::click_and_drag());
            let x0 = r.min.x + LEAD;
            st.sheet.origin = x0;
            let strip = |row: f32, size: f32, f: usize| Rect::from_min_size(pos2(x0 + f as f32 * cw, r.min.y + RULER + row * ROW), vec2(cw, ROW * size));
            let cell = |row: usize, f: usize| strip(rows + row as f32, 1.0, f);
            let groups = st.project.groups.clone();
            lines(ui, pos2(x0, r.min.y + RULER), vec2(cw, ROW), RULER, true);
            // Top row is the topmost layer.
            let view = ui.clip_rect();
            let at = |p: Pos2| {
                let f = ((p.x - x0) / cw).max(0.0) as usize;
                let y = p.y - view.min.y - RULER;
                let row = (p.y - r.min.y - RULER) / ROW;
                let col = rail.iter().find(|l| row >= l.at && row < l.at + l.size).and_then(|l| match l.item { Item::Layer(c) => Some(c), _ => None });
                (col.filter(|_| y >= 0.0), f)
            };
            let of = |c: usize, f: usize| if c == CAMERA { cell(tracks, f) } else {
                let item = if c >= GROUP { groups.get(c - GROUP).map(|g| Item::Group(g.obj)) } else { Some(Item::Layer(c)) };
                rail.iter().find(|l| Some(l.item) == item).filter(|l| l.size > 0.35).map_or(AWAY, |l| strip(l.at, l.size, f))
            };
            // camera row
            let clip = ui.clip_rect();
            let p = ui.painter().with_clip_rect(Rect::from_min_max(pos2(clip.min.x, clip.min.y + RULER), clip.max));
            if let Some(o) = st.project.object(st.project.camera) {
                for f in 0..frames { if o.has_key(f as f32) { diamond(&p, key_pos(cell(tracks, f), true), st.sheet.keys.contains(&(o.id, f as i32))) } }
            }
            // Ctrl + middle button: zoom, where the middle button alone pans.
            let zoom = ui.input(|i| i.modifiers.command && i.pointer.button_pressed(PointerButton::Middle)).then(|| ui.input(|i| i.pointer.interact_pos())).flatten();
            if let Some(q) = zoom.filter(|_| resp.contains_pointer() && st.sheet.panning.is_none()) {
                st.sheet.zooming = Some(Zooming { of: me, x: q.x, frame: ((q.x - x0) / cw).max(0.0) });
                ui.ctx().request_repaint();
            }
            grid(ui, st, &resp, frames, &of, &at, true);
            beats(ui, pos2(x0, r.min.y + RULER), cw, RULER, true);
            reached(st, (ui.clip_rect().max.x - x0) / cw);
            for i in 0..tracks { sound_bar(ui, st, i, cell(i, 0), cw, Rect::from_min_max(pos2(clip.min.x, clip.min.y + RULER), clip.max)) }
            // ruler, pinned to the top
            let rr = Rect::from_min_size(clip.min, vec2(clip.width(), RULER));
            let nums = Rect::from_min_size(rr.min, vec2(rr.width(), RULER - LANE));
            let lane = Rect::from_min_max(pos2(rr.min.x, nums.max.y), rr.max);
            let p = ui.painter().with_clip_rect(clip);
            p.rect_filled(rr, 0.0, theme::panel());
            p.rect_filled(nums, 0.0, theme::card());
            p.hline(rr.x_range(), rr.max.y - 0.5, Stroke::new(1.0_f32, theme::outline()));
            // The beat lines run on up through the onion strip, and stop under the frame numbers.
            let beat = Stroke::new(1.0_f32, theme::beat());
            let f0 = (((clip.min.x - x0) / cw.max(1.0) / 6.0).floor().max(0.0) as usize) * 6;
            let mut f = f0;
            while x0 + f as f32 * cw <= clip.max.x && f < f0 + 24000 { p.vline(x0 + f as f32 * cw, nums.max.y..=rr.max.y, beat); f += 6 }
            let range = st.project.play_range();
            let ra = Rect::from_min_max(pos2(x0 + range.0 as f32 * cw, nums.max.y - 3.0), pos2(x0 + (range.1 + 1) as f32 * cw, nums.max.y));
            p.rect_filled(ra, 1.5, theme::accent().gamma_multiply(0.8));
            // Frames composited with their effects and ready to play: a green line, as in Tahoma2D.
            if st.view.fx_live {
                let ready = Color32::from_rgb(0x5c, 0xc0, 0x6e);
                for f in st.view.fxc.ready() {
                    let x = x0 + f as f32 * cw;
                    if x + cw < clip.min.x || x > clip.max.x { continue }
                    p.rect_filled(Rect::from_min_max(pos2(x, nums.min.y), pos2(x + cw, nums.min.y + 3.0)), 0.0, ready);
                }
            }
            let every = if cw < 9.0 { 12 } else if cw < 22.0 { 6 } else { 2 };
            let first = ((clip.min.x - x0) / cw).max(0.0) as usize;
            let last = (first + (clip.width() / cw) as usize + 2).min(frames);
            for f in first..last {
                // On the beats: 1, then 6, 12, 18… (or every 2nd / 12th, by the zoom).
                if f == 0 || (f + 1) % every == 0 {
                    let c = if f == 0 || (f + 1) % 6 == 0 { theme::text() } else { theme::soft() };
                    p.text(pos2(x0 + (f as f32 + 0.5) * cw, nums.center().y), Align2::CENTER_CENTER, f + 1, FontId::proportional(12.0), c);
                }
            }
            let x = x0 + (st.frame as f32 + 0.5) * cw;
            p.line_segment([pos2(x, nums.max.y), pos2(x, clip.max.y)], Stroke::new(2.0_f32, theme::accent()));
            let ruler = ui.interact(nums, ui.id().with("ruler"), Sense::click_and_drag());
            number_bar(st, &ruler, |q| ((q.x - x0) / cw).max(0.0) as usize);
            onion_lane(ui, st, lane, true, x0, cw);
            let tag = Rect::from_center_size(pos2(x, nums.center().y), vec2(34.0, 19.0));
            p.rect_filled(tag, CORNER, theme::accent());
            p.text(tag.center(), Align2::CENTER_CENTER, st.frame + 1, FontId::proportional(12.5), theme::on_accent());
            // The left margin keeps the playhead clear of the layer list.
            if st.playing && st.sheet.zooming.is_none() { ui.scroll_to_rect(Rect::from_min_max(pos2(x - 30.0, clip.center().y), pos2(x + 40.0, clip.center().y + 1.0)), None) }
        });
        scroll_y = out.state.offset.y;
        // The wheel over the layers scrolls both sections together.
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        if dy != 0.0 && ui.rect_contains_pointer(head) || ui.input(|i| i.pointer.latest_pos().is_some_and(|q| head.contains(q))) && dy != 0.0 {
            let mut state = out.state;
            let max = (out.content_size.y - out.inner_rect.height()).max(0.0);
            state.offset.y = (state.offset.y - dy).clamp(0.0, max);
            state.store(ui.ctx(), out.id);
        }
    });
    // The frames area is one rounded container: whatever was drawn into its corners goes.
    for (c, dir) in [(body.right_top(), vec2(-1.0, 1.0)), (body.right_bottom(), vec2(-1.0, -1.0))] { notch(ui.painter(), c, dir, OUTER, theme::panel()) }
    // ---- layers section
    ui.interact(head, ui.id().with("layers"), Sense::click_and_drag());
    over_layers(ui, st, head);
    // The middle button held over the layers scrolls through them, as over the frames.
    if st.sheet.panning.is_none() && ui.input(|i| i.pointer.button_pressed(PointerButton::Middle) && i.pointer.interact_pos().is_some_and(|q| head.contains(q))) {
        (st.sheet.panning, st.sheet.pan_rows) = (Some(true), true);
        ui.ctx().request_repaint();
    }
    ui.painter().rect_filled(head, egui::Rounding { nw: OUTER, sw: OUTER, ne: 0.0, se: 0.0 }, theme::layers());
    // Where the layers meet the frames, they curve into them instead of meeting at a corner.
    for (c, dir) in [(head.right_top(), vec2(1.0, 1.0)), (head.right_bottom(), vec2(1.0, -1.0))] { fillet(ui.painter(), c, dir, FILLET, theme::layers()) }
    ui.painter().hline(head.x_range(), head.min.y + RULER - 0.5, Stroke::new(1.0_f32, theme::outline()));
    let top = Rect::from_min_size(head.min, vec2(head.width(), RULER));
    let mut tc = ui.new_child(egui::UiBuilder::new().max_rect(top.shrink2(vec2(6.0, (RULER - 26.0) / 2.0))).id_salt("addlayer"));
    crate::widgets::centered(&mut tc, "add", |ui| add_layer_button(ui, st));
    let list = Rect::from_min_max(pos2(head.min.x + 4.0, head.min.y + RULER), pos2(head.max.x - 9.0, head.max.y - 2.0));
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(list).id_salt("rows"), |ui| {
        ui.set_clip_rect(list.intersect(ui.clip_rect()));
        let place = |at: f32| Rect::from_min_size(pos2(list.min.x, list.min.y + at * ROW - scroll_y), vec2(list.width(), ROW - 1.0));
        let seen = |r: Rect| r.max.y >= list.min.y && r.min.y <= list.max.y;
        let shape = |st: &Studio| (st.project.columns.len(), st.project.groups.len());
        let before = shape(st);
        let clip = ui.clip_rect();
        for l in &rail {
            let rr = place(l.at);
            if l.size < 0.05 || !seen(rr) { continue }
            let rr = Rect::from_min_max(pos2((rr.min.x + l.depth as f32 * 14.0).min(rr.max.x - 60.0), rr.min.y), rr.max);
            ui.set_clip_rect(clip.intersect(Rect::from_min_max(pos2(clip.min.x, rr.min.y - 1.0), pos2(clip.max.x, rr.min.y + ROW * l.size))));
            for d in 0..l.depth { let x = list.min.x + 5.0 + d as f32 * 14.0; ui.painter().vline(x, rr.min.y..=rr.min.y + ROW, Stroke::new(1.0_f32, group_ink().gamma_multiply(0.6))); }
            match l.item { Item::Layer(c) => row_header(ui, st, rr, c), Item::Group(g) => group_header(ui, st, rr, g, true) }
            if shape(st) != before { break }
        }
        ui.set_clip_rect(clip);
        for i in 0..=tracks {
            let rr = place(rows + i as f32);
            if !seen(rr) { continue }
            if i == tracks { camera_header(ui, st, rr) } else if sound_header(ui, st, rr, i) { break }
        }
    });
    drop_layers(st);
    let edge = Rect::from_min_max(pos2(head.max.x - 7.0, head.min.y), pos2(head.max.x + 3.0, head.max.y));
    let g = ui.interact(edge, ui.id().with("layeredge"), Sense::drag());
    let hot = g.hovered() || g.dragged();
    ui.painter().rect_filled(Rect::from_center_size(pos2(head.max.x - 4.0, head.center().y), vec2(3.0, 34.0)), 1.5, if hot { theme::accent() } else { theme::outline() });
    if hot { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal) }
    if let (true, Some(q)) = (g.dragged(), g.interact_pointer_pos()) { st.prefs.layers = (q.x - head.min.x + 3.0).clamp(120.0, (full.width() * 0.7).max(121.0)) }
}

/// Corner radius of the timeline container, and of the curve joining its two sections.
const OUTER: f32 = 12.0;
const FILLET: f32 = 9.0;
/// The part of a square corner outside its rounding, painted over in `bg`. `dir` points into the
/// shape from the corner.
pub fn notch(p: &egui::Painter, c: Pos2, dir: egui::Vec2, r: f32, bg: Color32) { quarter(p, c, dir, r, bg) }
/// A fan of triangles from a corner to the quarter circle of radius `r` around `c + dir·r`.
fn quarter(p: &egui::Painter, c: Pos2, dir: egui::Vec2, r: f32, fill: Color32) {
    let o = c + dir * r;
    let pts: Vec<Pos2> = (0..=8).map(|i| {
        let t = i as f32 / 8.0 * std::f32::consts::FRAC_PI_2;
        o - vec2(dir.x * t.cos(), 0.0) * r - vec2(0.0, dir.y * t.sin()) * r
    }).collect();
    for w in pts.windows(2) { p.add(egui::Shape::convex_polygon(vec![c, w[0], w[1]], fill, Stroke::NONE)); }
}
/// A concave curve outside a corner, in `fill`: the edge running along `dir.x` bends smoothly
/// into the one running along `dir.y`.
fn fillet(p: &egui::Painter, c: Pos2, dir: egui::Vec2, r: f32, fill: Color32) { quarter(p, c, dir, r, fill) }

/// Onion skin bar, on both sides of the playhead, each mark switched on its own; dragging paints
/// several. Frames mode: one circle per frame. Exposed Frames Only: one square per drawing,
/// sitting on the frame where it is exposed, holds skipped. `origin` is the coordinate of frame 0 along the axis, `step` the size
/// of a frame.
fn onion_lane(ui: &mut Ui, st: &mut Studio, lane: Rect, horizontal: bool, origin: f32, step: f32) {
    let place = |f: usize| { let v = origin + (f as f32 + 0.5) * step; if horizontal { pos2(v, lane.center().y) } else { pos2(lane.center().x, v) } };
    let real = crate::canvas::onion_targets(&st.project, st.col, st.frame, st.view.onion_exposed);
    // Squares are settings, not drawings: every one of them is there to set, even on a scene of a
    // single frame, and the viewport shows whichever drawings exist within them.
    let targets: Vec<(i32, usize)> = if st.view.onion_exposed {
        let r = crate::canvas::ONION_REACH;
        (-r..=r).filter(|k| *k != 0 && st.frame as i32 + k >= 0)
            .map(|k| (k, real.iter().find(|t| t.0 == k).map_or((st.frame as i32 + k) as usize, |t| t.1))).collect()
    } else { real.clone() };
    let square = st.view.onion_exposed;
    // Squares sit side by side around the playhead, one step per drawing; circles sit on their frames.
    let here = st.frame as i64;
    let slot = move |k: i32, f: usize| if square { (here + k as i64).max(0) as usize } else { f };
    // A mark: a circle, or a square of the same area.
    let mark = |p: &egui::Painter, c: Pos2, r: f32, fill: Color32, edge: Stroke| {
        if square { p.rect(Rect::from_center_size(c, vec2(r * 1.8, r * 1.8)), 1.0, fill, edge) } else { p.circle(c, r, fill, edge) }
    };
    let resp = ui.interact(lane, ui.id().with(("onion", horizontal)), Sense::click_and_drag());
    let cur = st.frame;
    let under = |q: Pos2| {
        let f = ((if horizontal { q.x } else { q.y }) - origin) / step;
        if f < 0.0 { return None }
        let f = f as usize;
        if f == cur { Some((0, f)) } else if square { targets.iter().copied().find(|t| t.0 as i64 == f as i64 - here) } else { targets.iter().copied().find(|t| t.1 == f) }
    };
    let hover = resp.hover_pos().and_then(under);
    let frame_at = |q: Pos2| { let f = ((if horizontal { q.x } else { q.y }) - origin) / step; (f >= 0.0).then_some(f as usize) };
    // Ctrl + click pins a frame's onion skin, shown wherever the playhead goes (again to unpin).
    let ctrl = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
    if ctrl && resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
        if let Some(f) = resp.interact_pointer_pos().and_then(frame_at) { toggle_pin(st, f.min(st.project.len() + 500)) }
    }
    let press = resp.interact_pointer_pos().filter(|_| !ctrl && resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down())).and_then(under);
    if !ui.input(|i| i.pointer.primary_down()) { st.sheet.onion_paint = None }
    if let Some((k, _)) = press {
        if k == 0 { if ui.input(|i| i.pointer.primary_pressed()) { st.view.onion = !st.view.onion } } else {
            let on = *st.sheet.onion_paint.get_or_insert(!(st.view.onion && st.view.marks.contains(&k)));
            if on {
                st.view.marks.insert(k);
                st.view.onion = true;
                // Dots without any layer showing its onion skin would seem broken.
                if !(0..st.project.columns.len()).any(|c| st.project.skinned(c)) { if let Some(c) = st.project.columns.get_mut(st.col) { c.onion = true } }
            } else { st.view.marks.remove(&k); }
        }
    }
    let p = ui.painter_at(lane);
    let size = (step * 0.36).clamp(1.8, 5.0);
    // The frames shown on each side, joined to the playhead in their tint.
    for side in [-1, 1] {
        let mut l: Vec<(i32, usize)> = targets.iter().copied().filter(|t| t.0.signum() == side && st.view.marks.contains(&t.0)).collect();
        l.sort_by_key(|t| t.0.abs());
        if l.is_empty() { continue }
        let tint = if st.view.onion { theme::rgb(st.view.tex.tints[(side > 0) as usize]) } else { theme::off() };
        let pts: Vec<Pos2> = std::iter::once(place(st.frame)).chain(l.iter().map(|t| place(slot(t.0, t.1)))).collect();
        p.add(egui::Shape::line(pts, Stroke::new(1.5_f32, tint.gamma_multiply(0.8))));
    }
    for (k, f) in &targets {
        let c = place(slot(*k, *f));
        if !lane.expand(6.0).contains(c) { continue }
        let on = st.view.marks.contains(k);
        let tint = if st.view.onion { theme::rgb(st.view.tex.tints[(*k > 0) as usize]) } else { theme::off() };
        let hot = hover.is_some_and(|h| h.0 == *k);
        let r = size + if hot { 1.0 } else { 0.0 };
        // Frames that are off draw nothing until the pointer is over their slot.
        if hot {
            let slot = if horizontal { vec2(step, lane.height()) } else { vec2(lane.width(), step) };
            p.rect_filled(Rect::from_center_size(c, slot).shrink(1.0), 4.0_f32.min(step / 3.0), theme::hover());
        }
        if on { mark(&p, c, r, tint, Stroke::NONE); } else if hot { mark(&p, c, r, theme::mix(theme::hover(), theme::rgb(st.view.tex.tints[(*k > 0) as usize]), 0.45), Stroke::new(1.0_f32, theme::strong())); }
    }
    if st.view.onion { mark(&p, place(st.frame), size + 1.0, theme::accent_hot(), Stroke::NONE); }
    // Pinned frames: a half disc in the accent colour, standing on the bottom of the strip (on its
    // right edge in the Xsheet), without outline.
    let fill = theme::accent().gamma_multiply(if st.view.onion { 1.0 } else { 0.4 });
    let r = (step * 0.5 - 1.0).clamp(3.0, 7.0).min(if horizontal { lane.height() } else { lane.width() } - 2.0);
    for f in &st.view.onion_fixed {
        let c = origin + (*f as f32 + 0.5) * step;
        let base = if horizontal { pos2(c, lane.max.y) } else { pos2(lane.max.x, c) };
        if !lane.expand(r).contains(base) { continue }
        let pts: Vec<Pos2> = (0..=16).map(|i| {
            let a = std::f32::consts::PI * i as f32 / 16.0;
            let (u, v) = (-a.cos() * r, a.sin() * r);
            if horizontal { base + vec2(u, -v) } else { base + vec2(-v, u) }
        }).collect();
        p.add(egui::Shape::convex_polygon(pts, fill, Stroke::NONE));
    }
    resp.context_menu(|ui| {
        if icons::entry(ui, &ic::PREFERENCES, "Onion skin settings…").clicked() {
            st.sheet.onion_open = Some(pos2(ui.min_rect().center().x, lane.min.y));
            ui.close_menu();
        }
        ui.separator();
        let v = &mut st.view;
        crate::widgets::check(ui, &mut v.onion, "Show onion skin");
        onion_mode(ui, &mut v.onion_exposed);
        ui.separator();
        for (name, a, b) in [("1 before, 1 after", 1, 1), ("3 before, 3 after", 3, 3), ("5 before", 5, 0), ("All", crate::canvas::ONION_REACH, crate::canvas::ONION_REACH), ("None", 0, 0)] {
            if icons::labeled(ui, &ic::ONIONSKIN_ON, name).clicked() { v.onion_range(-1, a); v.onion_range(1, b); ui.close_menu() }
        }
        if !v.onion_fixed.is_empty() && icons::labeled(ui, &ic::X, "Unpin all fixed onion skins").clicked() { v.onion_fixed.clear(); ui.close_menu() }
    });
    if let Some((k, f)) = hover {
        let t = if k == 0 { "Onion skin on / off
Ctrl + click on a frame: fixed onion skin".to_string() }
            else if square && !real.iter().any(|t| t.0 == k) { format!("Drawing {k:+} (none yet: shown once it exists)") }
            else { format!("{} {k:+} (frame {})", if square { "Drawing" } else { "Frame" }, f + 1) };
        resp.on_hover_text(t);
    }
}

/// Frames or Exposed Frames Only, as radio choices with what each does.
pub fn onion_mode(ui: &mut Ui, exposed: &mut bool) {
    crate::widgets::radio(ui, exposed, false, "Frames").on_hover_text("Circles: each one is a frame before or after the playhead");
    crate::widgets::radio(ui, exposed, true, "Exposed Frames Only").on_hover_text("Squares: each one is a drawing before or after, wherever it is exposed; frames that hold a drawing are skipped");
}

/// One sound on the timeline: its waveform, moved by dragging.
fn sound_bar(ui: &mut Ui, st: &mut Studio, i: usize, zero: Rect, cw: f32, view: Rect) {
    let fps = st.project.fps;
    let s = &mut st.project.sounds[i];
    let r = Rect::from_min_size(pos2(zero.min.x + s.start as f32 * cw, zero.min.y + 1.0), vec2(s.len(fps) as f32 * cw, ROW - 3.0));
    let vis = r.intersect(view);
    if !vis.is_positive() { return }
    let resp = ui.interact(vis, ui.id().with(("sound", s.id)), Sense::click_and_drag());
    let p = ui.painter().with_clip_rect(vis);
    let ink = if s.muted { theme::off() } else { theme::tone(Color32::from_rgb(0x6c, 0xc4, 0xb8)) };
    p.rect_filled(r, CORNER, theme::mix(theme::frames(), ink, if resp.hovered() { 0.34 } else { 0.26 }));
    match crate::media::pcm(&s.path, ui.ctx()) {
        Some(d) => {
            let mut x = vis.min.x;
            while x < vis.max.x && x < vis.min.x + 20000.0 {
                let at = |x: f32| ((x - r.min.x) / cw / fps.max(1.0) * 100.0) as usize;
                let (a, b) = (at(x), at(x + 2.0).max(at(x) + 1));
                let v = d.peaks.get(a..b.min(d.peaks.len())).and_then(|l| l.iter().max()).copied().unwrap_or(0) as f32 / 255.0 * s.volume.min(1.0);
                p.vline(x, egui::Rangef::point(r.center().y).expand(0.5 + v * (r.height() / 2.0 - 2.0)), Stroke::new(1.0_f32, ink));
                x += 2.0;
            }
        }
        None => { p.text(vis.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, if s.path.exists() { "Reading sound…" } else { "File not found. Right-click to relink it." }, FontId::proportional(11.5), theme::soft()); }
    }
    let at = |q: Pos2| ((q.x - zero.min.x) / cw).floor() as i64;
    if let (true, Some(q)) = (resp.drag_started(), ui.input(|i| i.pointer.press_origin())) { ui.data_mut(|d| d.insert_temp(resp.id, at(q) - s.start as i64)) }
    if let (true, Some(q)) = (resp.dragged(), resp.interact_pointer_pos()) {
        let grab: i64 = ui.data(|d| d.get_temp(resp.id)).unwrap_or(0);
        s.start = (at(q) - grab).max(0) as usize;
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    resp.context_menu(|ui| sound_menu(ui, st, i));
}
fn sound_menu(ui: &mut Ui, st: &mut Studio, i: usize) {
    let Some(s) = st.project.sounds.get_mut(i) else { return };
    ui.set_min_width(190.0);
    crate::widgets::check(ui, &mut s.muted, "Mute");
    let mut v = s.volume * 100.0;
    if crate::widgets::slider(ui, "Volume (%)", &mut v, 0.0..=200.0) { s.volume = v / 100.0 }
    if icons::labeled(ui, &ic::FRAME_PREV, "Move to first frame").clicked() { s.start = 0; ui.close_menu() }
    if icons::labeled(ui, &ic::FILE_FOLDER, "Relink…").clicked() {
        ui.close_menu();
        let id = s.id;
        crate::web::pick(st, &[("Sound or video", &["mp3", "wav", "mp4", "mov"])], false, move |st, l| {
            let (Some(f), Some(s)) = (l.into_iter().next(), st.project.sounds.iter_mut().find(|s| s.id == id)) else { return };
            match crate::media::probe(&f) { Ok(i) if i.audio => { s.seconds = i.seconds; s.path = f } Ok(_) => st.status = "That file has no sound".into(), Err(e) => st.status = e }
        });
        return;
    }
    if icons::labeled(ui, &ic::TRASH, "Remove sound").clicked() { st.project.sounds.remove(i); ui.close_menu() }
}
/// Header of a sound track. Returns whether the track was removed.
fn sound_header(ui: &mut Ui, st: &mut Studio, r: Rect, i: usize) -> bool {
    let Some(s) = st.project.sounds.get_mut(i) else { return true };
    let id = s.id;
    let bg = ui.interact(r, ui.id().with(("soundhdr", id)), Sense::click());
    ui.painter().rect_filled(r, 7.0, if bg.hovered() { theme::hover() } else { theme::layer() });
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(6.0, 3.0))).id_salt(id).layout(egui::Layout::left_to_right(egui::Align::Center)));
    c.set_clip_rect(r.intersect(ui.clip_rect()));
    c.spacing_mut().item_spacing.x = 4.0;
    let mut on = !s.muted;
    if icons::switch(&mut c, &mut on, &ic::SOUND, &ic::MUTE_IPO_ON, "Mute or unmute").clicked() { s.muted = !s.muted }
    c.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui.available_width() > 120.0 {
            let mut v = s.volume * 100.0;
            if ui.add_sized([54.0, 22.0], egui::DragValue::new(&mut v).range(0.0..=200.0).max_decimals(0).suffix("%")).on_hover_text("Volume").changed() { s.volume = v / 100.0 }
        }
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(egui::RichText::new(&s.name).size(13.0).color(if s.muted { theme::dim() } else { theme::strong() })).truncate().selectable(false)));
    });
    bg.context_menu(|ui| sound_menu(ui, st, i));
    st.project.sounds.get(i).is_none_or(|s| s.id != id)
}
/// What can be done with a video still in one piece.
pub fn clip_menu(ui: &mut Ui, st: &mut Studio, col: usize) {
    if icons::labeled(ui, &ic::FILE_MOVIE, "Apply Video…").on_hover_text("Turn the video into drawings that can be edited").clicked() { crate::dialogs::ask_apply(st, col); ui.close_menu() }
    if icons::labeled(ui, &ic::FRAME_PREV, "Move to first frame").clicked() { if let Some(c) = st.project.columns[col].clip.as_mut() { c.start = 0 } ui.close_menu() }
    if icons::labeled(ui, &ic::FILE_FOLDER, "Relink…").clicked() {
        ui.close_menu();
        if let Some(f) = crate::web::FileDialog::new().add_filter("Video", &crate::media::VIDEOS).pick_file() {
            match crate::media::probe(&f) {
                Ok(i) if i.w > 0 => if let Some(c) = st.project.columns[col].clip.as_mut() { *c = crate::media::Clip { path: f, start: c.start, seconds: i.seconds, w: i.w, h: i.h } },
                Ok(_) => st.status = "That file has no picture".into(), Err(e) => st.status = e,
            }
        }
    }
}

pub fn group_ink() -> Color32 { theme::tone(Color32::from_rgb(0xd8, 0xa8, 0x5c)) }
/// Header of a group: the same switches as a layer, for everything inside.
fn group_header(ui: &mut Ui, st: &mut Studio, r: Rect, g: u32, horizontal: bool) {
    let bg = ui.interact(r.intersect(ui.clip_rect()), ui.id().with(("grp", horizontal, g)), Sense::click_and_drag());
    let on = st.obj == g;
    let tint = |k: f32| theme::mix(if bg.hovered() { theme::hover() } else { theme::layer() }, group_ink(), k);
    if horizontal { ui.painter().rect_filled(r, 7.0, if on { theme::accent() } else { tint(0.16) }); }
    else if on { head_fill(ui, r, theme::accent(), theme::mix(theme::layer(), theme::accent(), 0.25)) }
    else { head_fill(ui, r, tint(0.28), tint(0.1)) }
    let fg = if on { theme::on_accent() } else { theme::strong() };
    bg.context_menu(|ui| { if st.obj != g { st.select_group(g) } group_menu(ui, st, g) });
    if st.project.group(g).is_none() { return }
    let mut name = Rect::NOTHING;
    let fold = |ui: &mut Ui, st: &mut Studio| {
        let (t, resp) = ui.allocate_exact_size(vec2(18.0, 22.0), Sense::click());
        let Some(x) = st.project.group_mut(g) else { return };
        if resp.on_hover_text("Open or close the group").clicked() { x.open = !x.open }
        crate::widgets::triangle(ui.painter(), t.center(), group_id(g), x.open, fg);
        icons::inline(ui, &ic::FILE_FOLDER);
    };
    let toggles = |ui: &mut Ui, st: &mut Studio| {
        let Some(x) = st.project.group_mut(g) else { return };
        icons::switch(ui, &mut x.visible, &ic::HIDE_OFF, &ic::HIDE_ON, "Show or hide the group");
        icons::switch(ui, &mut x.onion, &ic::ONIONSKIN_ON, &ic::ONIONSKIN_OFF, "Onion skin on every layer inside");
        icons::switch(ui, &mut x.locked, &ic::LOCKED, &ic::UNLOCKED, "Lock every layer inside");
    };
    if !horizontal {
        let mut band = head_line(ui, r, X_BAND / 2.0);
        if on { icons::on_accent(&mut band) }
        band.push_id(("grpn", g), |ui| {
            fold(ui, st);
            name = Rect::from_min_max(pos2(ui.cursor().min.x + 2.0, r.min.y + 2.0), pos2(r.max.x - 5.0, r.min.y + X_BAND - 2.0));
            name_cell(ui, st, g, name, fg);
        });
        head_line(ui, r, X_LINES[0]).push_id(("grps", g), |ui| {
            if let Some(x) = st.project.group_mut(g) {
                quiet(ui, &mut x.visible, true, &ic::HIDE_OFF, &ic::HIDE_ON, "Show or hide the group");
                quiet(ui, &mut x.onion, true, &ic::ONIONSKIN_ON, &ic::ONIONSKIN_OFF, "Onion skin on every layer inside");
                quiet(ui, &mut x.locked, true, &ic::LOCKED, &ic::UNLOCKED, "Lock every layer inside");
            }
            head_fx(ui, st, g);
        });
        head_line(ui, r, X_LINES[1]).push_id(("grpb", g), |ui| head_blend(ui, st, g, ui.available_width()));
        return layer_input(ui, st, &bg, r, g, name, horizontal);
    }
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(6.0, 3.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.set_clip_rect(r.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing = vec2(3.0, 3.0);
    child.spacing_mut().interact_size.y = 22.0;
    if on { icons::on_accent(&mut child) }
    child.push_id(("grpw", g), |ui| {
        toggles(ui, st);
        fold(ui, st);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.available_width() > 100.0 { fx_badges(ui, st, g, true) }
            if ui.available_width() > 120.0 { blend_combo(ui, st, g, (ui.available_width() - 90.0).clamp(54.0, 92.0)) }
            if ui.available_width() > 130.0 { group_opacity(ui, st, g) }
            let left = ui.available_rect_before_wrap();
            name = Rect::from_min_max(pos2(left.min.x + 3.0, r.min.y + 3.0), pos2(left.max.x - 3.0, r.max.y - 3.0));
            name_cell(ui, st, g, name, fg);
        });
    });
    layer_input(ui, st, &bg, r, g, name, horizontal);
}
/// A header of the Xsheet: a band for the name, in the colour that says what is selected, over a
/// calmer ground that leaves the controls readable.
fn head_fill(ui: &Ui, r: Rect, band: Color32, ground: Color32) {
    ui.painter().rect_filled(r, 7.0, ground);
    let top = Rect::from_min_size(r.min, vec2(r.width(), X_BAND));
    ui.painter().rect_filled(top, egui::Rounding { nw: 7.0, ne: 7.0, sw: 0.0, se: 0.0 }, band);
}
/// One line of a header of the Xsheet, centred `y` under its top.
fn head_line(ui: &mut Ui, r: Rect, y: f32) -> Ui {
    let line = Rect::from_center_size(pos2(r.center().x, r.min.y + y), vec2(r.width() - 12.0, 26.0));
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(line).layout(egui::Layout::left_to_right(egui::Align::Center)));
    c.set_clip_rect(r.intersect(ui.clip_rect()));
    c.spacing_mut().item_spacing = vec2(3.0, 0.0);
    c
}
/// A switch that fades while it is off, when `calm`.
fn quiet(ui: &mut Ui, v: &mut bool, calm: bool, on: &icons::Icon, off: &icons::Icon, tip: &str) {
    ui.scope(|ui| {
        if calm && !*v { ui.visuals_mut().widgets.noninteractive.fg_stroke.color = asleep() }
        icons::switch(ui, v, on, off, tip);
    });
}
/// Ink of what is off on a header.
fn asleep() -> Color32 { theme::mix(theme::layer(), theme::text(), 0.45) }
/// The quick effects at the end of a header's line, on a ground of their own.
fn head_fx(ui: &mut Ui, st: &mut Studio, obj: u32) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let ground = ui.painter().add(egui::Shape::Noop);
        let r = ui.scope(|ui| add_fx(ui, st, obj, true)).response.rect;
        ui.painter().set(ground, egui::Shape::rect_filled(r, 8.0, theme::mix(theme::layer(), theme::strong(), 0.1)));
    });
}
/// The blend mode on a header of the Xsheet, compact enough to stand beside the opacity.
fn head_blend(ui: &mut Ui, st: &mut Studio, obj: u32, w: f32) {
    ui.scope(|ui| {
        ui.style_mut().override_font_id = Some(FontId::proportional(11.5));
        let s = ui.spacing_mut();
        (s.button_padding.x, s.icon_width, s.icon_spacing) = (6.0, 9.0, 2.0);
        blend_combo(ui, st, obj, w)
    });
}
fn group_opacity(ui: &mut Ui, st: &mut Studio, g: u32) {
    let (f, auto) = (st.frame as f32, st.prefs.auto_key);
    let Some(o) = st.project.object_mut(g) else { return };
    let c = &mut o.channels[OPACITY];
    let mut v = c.base(f);
    let d = egui::DragValue::new(&mut v).range(0.0..=100.0).max_decimals(0).suffix("%");
    let r = ui.scope(|ui| {
        if c.animated() { ui.visuals_mut().override_text_color = Some(ink(c)) }
        ui.add_enabled(!c.locked, d).on_hover_text("Opacity of the group")
    }).inner;
    if r.changed() { c.put(f, v, auto) }
    r.context_menu(|ui| if key_items(ui, c, f) { ui.close_menu() });
}
fn group_menu(ui: &mut Ui, st: &mut Studio, g: u32) {
    let mut done = true;
    if icons::labeled(ui, &ic::FONT_DATA, "Rename").clicked() { st.sheet.rename = Some((g, st.project.name_of(g).to_string(), true)) }
    else if st.obj == g && clip_items(ui, st) {}
    else if icons::labeled(ui, &ic::ADD, "New layer inside").clicked() { st.select_group(g); repeat::add_layer(st, LevelKind::Raster) }
    else if icons::labeled(ui, &ic::FILE_FOLDER, "Put in a new group").clicked() { st.select_group(g); repeat::new_group(st, true) }
    else if icons::labeled(ui, &ic::TRIA_UP, "Move up").clicked() { nudge(st, g, true) }
    else if icons::labeled(ui, &ic::TRIA_DOWN, "Move down").clicked() { nudge(st, g, false) }
    else if icons::labeled(ui, &ic::LOOP_BACK, "Ungroup").clicked() {
        keep_active(st, |p| p.ungroup(g));
        let c = st.col;
        st.select_column(c);
    }
    else if icons::labeled(ui, &ic::TRASH, "Delete the group and its layers").clicked() {
        keep_active(st, |p| p.remove_group(g));
        let left = st.project.columns.len();
        if left > 0 { st.select_column(st.col.min(left - 1)) } else { st.col = 0; st.obj = st.project.camera }
    }
    else {
        done = false;
        ui.separator();
        if let Some(x) = st.project.group_mut(g) { crate::widgets::check(ui, &mut x.light, "Stays lit on the light table"); }
    }
    if done { ui.close_menu() }
}
/// Move a layer or a group one step up or down.
fn nudge(st: &mut Studio, obj: u32, up: bool) {
    repeat::first(st, if up { "Move up" } else { "Move down" }, |st| keep_active(st, |p| p.nudge(obj, up)), move |st| { let o = st.obj; keep_active(st, |p| p.nudge(o, up)) })
}
/// Reorder something, then find the active layer again: its number may have changed.
pub fn keep_active(st: &mut Studio, f: impl FnOnce(&mut Project)) {
    let o = st.project.columns.get(st.col).map(|c| c.obj);
    f(&mut st.project);
    (st.sheet.sel, st.sheet.loop_open) = (None, None);
    if let Some(c) = o.and_then(|o| st.project.column_of(o)) { st.col = c }
}

fn camera_header(ui: &mut Ui, st: &mut Studio, r: Rect) {
    let on = st.obj == st.project.camera;
    let p = ui.painter_at(r);
    p.rect_filled(r, 7.0, if on { theme::accent() } else { theme::layer() });
    let c = if on { theme::on_accent() } else { theme::text() };
    icons::paint(&p, pos2(r.min.x + 16.0, r.center().y), 17.0, &ic::OUTLINER_OB_CAMERA, c);
    p.text(pos2(r.min.x + 32.0, r.center().y), Align2::LEFT_CENTER, st.project.name_of(st.project.camera), FontId::proportional(13.0), c);
    if ui.interact(r, ui.id().with("cam"), Sense::click()).clicked() { st.obj = st.project.camera; st.sheet.layers.clear() }
    // Under every layer: the bottom of the scene, outside any group.
    if let Some(LayerDrag(o)) = egui::DragAndDrop::payload::<LayerDrag>(ui.ctx()).as_deref() {
        if ui.input(|i| i.pointer.latest_pos()).is_some_and(|q| r.contains(q) && ui.clip_rect().contains(q)) {
            ui.painter().hline(r.x_range(), r.min.y, Stroke::new(3.0_f32, theme::select()));
            if ui.input(|i| i.pointer.any_released()) { st.sheet.layer_drop = Some((*o, 0, None)); egui::DragAndDrop::clear_payload(ui.ctx()) }
        }
    }
}

/// Note that the pointer is over the layer list `r`. With the pen away from the tablet there is no
/// pointer: what was clicked last decides.
fn over_layers(ui: &Ui, st: &mut Studio, r: Rect) {
    st.sheet.over_layers |= ui.rect_contains_pointer(r) || st.sheet.layer_focus && ui.ctx().pointer_latest_pos().is_none();
}
/// Cut, copy, paste and duplicate, for a layer's or a group's menu. True when one was chosen.
fn clip_items(ui: &mut Ui, st: &mut Studio) -> bool {
    use crate::layer_clip as lc;
    let what = if st.project.group(st.obj).is_some() { "group" } else if selected_layers(st).len() > 1 { "layers" } else { "layer" };
    let list: [(&str, &icons::Icon, fn(&mut Studio), &str); 4] = [("Cut", &ic::X, lc::cut, "Ctrl X"), ("Copy", &ic::COPYDOWN, lc::copy, "Ctrl C"), ("Paste", &ic::PASTEDOWN, lc::paste, "Ctrl V"), ("Duplicate", &ic::DUPLICATE, lc::duplicate, "Ctrl D")];
    for (n, i, f, k) in list {
        let paste = n == "Paste";
        if paste && st.sheet.layer_clip.is_empty() { continue }
        let label = if paste { format!("Paste layers  ({k})") } else { format!("{n} {what}  ({k})") };
        if icons::labeled(ui, i, &label).clicked() { repeat::run(st, &format!("{n} layers"), f); return true }
    }
    false
}
/// Selected layers from the bottom up. The active layer is always one of them.
pub fn selected_layers(st: &Studio) -> Vec<u32> {
    let active = st.project.columns.get(st.col).map(|c| c.obj);
    let many = active.is_some_and(|a| st.sheet.layers.contains(&a));
    st.project.columns.iter().map(|c| c.obj).filter(|o| Some(*o) == active || many && st.sheet.layers.contains(o)).collect()
}
/// Click selects, Ctrl adds or removes, Shift selects everything in between.
fn pick_layer(st: &mut Studio, col: usize, ctrl: bool, shift: bool) {
    let Some(obj) = st.project.columns.get(col).map(|c| c.obj) else { return };
    let mut set: BTreeSet<u32> = selected_layers(st).into_iter().collect();
    if shift {
        let from = st.sheet.anchor.filter(|o| set.contains(o)).and_then(|o| st.project.column_of(o)).unwrap_or(st.col).min(st.project.columns.len() - 1);
        let (a, b) = (from.min(col), from.max(col));
        set = st.project.columns[a..=b].iter().map(|c| c.obj).collect();
    } else if ctrl {
        if set.contains(&obj) && set.len() > 1 {
            set.remove(&obj);
            st.sheet.layers = set;
            unpick(st, obj);
            return;
        }
        set.insert(obj);
    } else { set = BTreeSet::from([obj]) }
    st.select_column(col);
    st.sheet.layers = set;
    if !shift { st.sheet.anchor = Some(obj) }
    picked(st, obj, ctrl || shift);
}
/// Note a pick: added to the order, or starting it again.
fn picked(st: &mut Studio, obj: u32, adding: bool) {
    let p = &mut st.sheet.picked;
    if !adding { p.clear() }
    p.retain(|o| *o != obj);
    p.push(obj);
}
/// Taken out of the selection: the one picked before it becomes the active one.
fn unpick(st: &mut Studio, obj: u32) {
    st.sheet.picked.retain(|o| *o != obj);
    if st.obj != obj { return }
    let set = &st.sheet.layers;
    let next = st.sheet.picked.iter().rev().find(|o| set.contains(o)).copied().or_else(|| set.iter().next_back().copied());
    if let Some(o) = next { activate(st, o) }
}
fn activate(st: &mut Studio, obj: u32) {
    match st.project.column_of(obj) { Some(c) => st.select_column(c), None => st.obj = obj }
}
/// Everything selected, layers, pegs and cameras, in the project's order. The active object is
/// always one of them.
pub fn selected_objects(st: &Studio) -> Vec<u32> {
    let many = st.sheet.layers.contains(&st.obj);
    st.project.objects.iter().map(|o| o.id).filter(|o| *o == st.obj || many && st.sheet.layers.contains(o)).collect()
}
/// Of these, the one picked last: the active object (a pick makes it active, taking it out of
/// the selection hands that on to the one picked before), else the latest in the order.
pub fn last_picked(st: &Studio, objs: &[u32]) -> Option<u32> {
    objs.contains(&st.obj).then_some(st.obj)
        .or_else(|| st.sheet.picked.iter().rev().find(|o| objs.contains(o)).copied())
        .or_else(|| objs.last().copied())
}
/// A click in the Stage panel: alone, with Ctrl added or taken out, with Shift everything
/// between it and the active object in `order` (the rows as shown). Groups are picked alone.
pub fn pick_object(st: &mut Studio, obj: u32, ctrl: bool, shift: bool, order: &[u32]) {
    if st.project.group(obj).is_some() { st.select_group(obj); st.sheet.picked = vec![obj]; return }
    let mut set: BTreeSet<u32> = selected_objects(st).into_iter().collect();
    if shift {
        let at = |o: u32| order.iter().position(|x| *x == o);
        if let (Some(a), Some(b)) = (at(st.sheet.anchor.filter(|o| set.contains(o)).unwrap_or(st.obj)), at(obj)) {
            set = order[a.min(b)..=a.max(b)].iter().copied().filter(|o| st.project.group(*o).is_none()).collect();
        } else { set.insert(obj); }
    } else if ctrl {
        if set.contains(&obj) && set.len() > 1 {
            set.remove(&obj);
            st.sheet.layers = set;
            unpick(st, obj);
            return;
        }
        set.insert(obj);
    } else { set = BTreeSet::from([obj]) }
    activate(st, obj);
    st.sheet.layers = set;
    if !shift { st.sheet.anchor = Some(obj) }
    picked(st, obj, ctrl || shift);
}
/// Selection, renaming and reordering on the header of a layer or a group, in both orientations.
fn layer_input(ui: &mut Ui, st: &mut Studio, bg: &egui::Response, r: Rect, obj: u32, name: Rect, horizontal: bool) {
    let col = st.project.column_of(obj);
    let m = ui.input(|i| i.modifiers);
    if bg.clicked() { match col { Some(c) => pick_layer(st, c, m.command, m.shift), None => st.select_group(obj) } st.sheet.layer_focus = true; }
    if bg.double_clicked() && bg.interact_pointer_pos().is_some_and(|q| name.contains(q)) {
        st.sheet.rename = Some((obj, st.project.name_of(obj).to_string(), true));
    }
    // Only the left button moves layers: the middle one scrolls through them.
    if let (true, Some(c), true) = (bg.drag_started_by(PointerButton::Primary), col, m.command || m.shift) {
        // With Ctrl or Shift, a pen that slips as it taps still picks: nothing is carried away.
        pick_layer(st, c, m.command, m.shift);
        st.sheet.layer_focus = true;
    } else if bg.drag_started_by(PointerButton::Primary) {
        match col { Some(c) if !selected_layers(st).contains(&obj) => pick_layer(st, c, false, false), None => st.select_group(obj), _ => {} }
        bg.dnd_set_drag_payload(LayerDrag(obj));
    }
    if let Some(p) = st.project.object(obj).and_then(|o| o.parent) {
        if ui.input(|i| i.pointer.latest_pos()).is_some_and(|q| name.contains(q)) { bg.clone().on_hover_text(format!("Follows {}", st.project.name_of(p))); }
    }
    let Some(dragged) = egui::DragAndDrop::payload::<LayerDrag>(ui.ctx()).map(|d| d.0) else { return };
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    let Some(q) = ui.input(|i| i.pointer.latest_pos()).filter(|q| r.expand(1.0).contains(*q) && ui.clip_rect().contains(*q)) else { return };
    // Timeline rows go from the topmost layer down; Xsheet columns from the bottom layer on.
    let t = if horizontal { (q.y - r.min.y) / r.height() } else { (q.x - r.min.x) / r.width() };
    let s = Stroke::new(3.0_f32, theme::select());
    let edge = |first: bool| if horizontal { ui.painter().hline(r.x_range(), if first { r.min.y } else { r.max.y }, s); } else { ui.painter().vline(if first { r.min.x } else { r.max.x }, r.y_range(), s); };
    let p = &st.project;
    let (to, group) = match col {
        Some(c) => { let up = (t < 0.5) == horizontal; edge(t < 0.5); (c + up as usize, p.group_of(obj)) }
        None => {
            let (first, top) = (p.members(obj).first().copied().unwrap_or(p.group(obj).map_or(0, |g| g.slot)), p.members(obj).last().map_or(p.group(obj).map_or(0, |g| g.slot), |c| c + 1));
            let at = if horizontal { top } else { first };
            // The near edge leaves the group; the rest of its header goes inside.
            if t < 0.28 { edge(true); (at, p.group_of(obj)) } else { ui.painter().rect_stroke(r.shrink(1.0), 7.0, Stroke::new(2.0_f32, theme::select())); (at, Some(obj)) }
        }
    };
    if ui.input(|i| i.pointer.any_released()) {
        egui::DragAndDrop::clear_payload(ui.ctx());
        if dragged != obj { st.sheet.layer_drop = Some((dragged, to, group)) }
    }
}
fn drop_layers(st: &mut Studio) {
    let Some((obj, to, group)) = st.sheet.layer_drop.take() else { return };
    let moving = if st.project.group(obj).is_some() { vec![obj] } else { selected_layers(st) };
    keep_active(st, |p| p.arrange(&moving, to, group));
    if st.project.group(obj).is_none() { let c = st.col; st.select_column(c) }
}
/// The name, or the field that edits it.
fn name_cell(ui: &mut Ui, st: &mut Studio, obj: u32, r: Rect, color: Color32) {
    if r.width() < 10.0 { return }
    if let Some((o, mut text, focus)) = st.sheet.rename.take() {
        if o == obj {
            let resp = ui.put(r, egui::TextEdit::singleline(&mut text).margin(vec2(4.0, 3.0)).vertical_align(egui::Align::Center));
            if focus { resp.request_focus() }
            if resp.lost_focus() && !focus {
                let keep = !ui.input(|i| i.key_pressed(Key::Escape)) && !text.trim().is_empty();
                if let (true, Some(x)) = (keep, st.project.object_mut(obj)) { x.name = text.trim().to_string() }
            } else { st.sheet.rename = Some((o, text, false)) }
            return;
        }
        st.sheet.rename = Some((o, text, focus));
    }
    let parent = st.project.object(obj).and_then(|o| o.parent);
    let mut job = egui::text::LayoutJob::simple_singleline(st.project.name_of(obj).to_string(), FontId::proportional(13.0), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - if parent.is_some() { 16.0 } else { 0.0 });
    let g = ui.painter().layout_job(job);
    let used = g.size().x;
    ui.painter().galley(pos2(r.min.x, r.center().y - g.size().y / 2.0), g, color);
    if let Some(p) = parent { parent_note(ui, st, p, r, used, color) }
}

fn row_header(ui: &mut Ui, st: &mut Studio, r: Rect, col: usize) {
    let obj = st.project.columns[col].obj;
    let video = st.project.columns[col].clip.is_some();
    let kind = st.project.levels.get(&st.project.columns[col].level).map(|l| l.kind);
    let bg = ui.interact(r, ui.id().with(("hdr", obj)), Sense::click_and_drag());
    let fg = row_fill(ui, st, r, col, bg.hovered());
    bg.context_menu(|ui| { if !selected_layers(st).contains(&obj) { pick_layer(st, col, false, false) } column_menu(ui, st, col) });
    if st.project.columns.get(col).is_none_or(|c| c.obj != obj) { return }
    let inner = r.shrink2(vec2(6.0, 3.0));
    let mut name = Rect::NOTHING;
    {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)));
        child.set_clip_rect(r.intersect(ui.clip_rect()));
        let ui = &mut child;
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.spacing_mut().interact_size.y = 22.0;
        if st.col == col && fg == theme::on_accent() { icons::on_accent(ui) }
        ui.push_id(obj, |ui| {
            switches(ui, st, col, false);
            if video { movie_icon(ui) } else if let Some(k) = kind { kind_icon(ui, k) }
            // Effects and blend mode from the right; the name takes what remains.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let w = ui.available_width();
                if w > 100.0 { fx_badges(ui, st, obj, true) }
                if ui.available_width() > 110.0 { opacity_pill(ui, st, obj, 46.0) }
                if ui.available_width() > 120.0 { blend_combo(ui, st, obj, (ui.available_width() - 90.0).clamp(54.0, 92.0)) }
                let left = ui.available_rect_before_wrap();
                name = Rect::from_min_max(pos2(left.min.x + 3.0, r.min.y + 3.0), pos2(left.max.x - 3.0, r.max.y - 3.0));
                name_cell(ui, st, obj, name, fg);
            });
        });
    }
    layer_input(ui, st, &bg, r, obj, name, true);
}
/// Background of a layer header; returns the colour its text needs.
fn row_fill(ui: &Ui, st: &Studio, r: Rect, col: usize, hot: bool) -> Color32 {
    let (active, also) = (st.col == col && st.obj != st.project.camera && st.project.group(st.obj).is_none(), selected_layers(st).contains(&st.project.columns[col].obj));
    let fill = if active { theme::accent() } else if also { theme::mix(theme::layer(), theme::accent(), 0.55) } else if hot { theme::hover() } else { theme::layer() };
    ui.painter().rect_filled(r, 7.0, fill);
    if active { theme::on_accent() } else { theme::strong() }
}
/// The same for a column of the Xsheet, on the band of its name. Gives the ink of the name.
fn column_fill(ui: &Ui, st: &Studio, r: Rect, col: usize, hot: bool) -> Color32 {
    let (active, also) = (st.col == col && st.obj != st.project.camera && st.project.group(st.obj).is_none(), selected_layers(st).contains(&st.project.columns[col].obj));
    let tint = |k: f32| theme::mix(theme::layer(), theme::accent(), k);
    if active { head_fill(ui, r, theme::accent(), tint(0.25)) }
    else if also { head_fill(ui, r, tint(0.55), tint(0.12)) }
    else { head_fill(ui, r, if hot { theme::hover() } else { theme::mix(theme::layer(), theme::strong(), 0.06) }, theme::layer()) }
    if active { theme::on_accent() } else { theme::strong() }
}
fn movie_icon(ui: &mut Ui) {
    let (r, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
    icons::paint(ui.painter(), r.center(), 17.0, &ic::FILE_MOVIE, theme::tone(Color32::from_rgb(0xc8, 0xa6, 0xf0)));
    resp.on_hover_text("Video, locked against drawing. Right-click it for Apply Video.");
}
fn kind_icon(ui: &mut Ui, k: LevelKind) {
    let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
    let c = match k { LevelKind::Vector => Color32::from_rgb(0x8f, 0xc4, 0xe6), LevelKind::Toonz => Color32::from_rgb(0xe6, 0xc0, 0x7c), LevelKind::Raster => Color32::from_rgb(0x98, 0xd6, 0xa2) };
    // On the highlight colour of the active layer, the pale ink reads in every theme.
    let c = if theme::light() && icons::ink(ui) != theme::text() { theme::on_accent() } else { theme::tone(c) };
    icons::paint(ui.painter(), r.center(), 17.0, crate::panels::level_icon(k), c);
}
/// Visibility, onion skin and lock: independent for every layer, active or not.
fn switches(ui: &mut Ui, st: &mut Studio, col: usize, calm: bool) {
    let c = &mut st.project.columns[col];
    quiet(ui, &mut c.visible, calm, &ic::HIDE_OFF, &ic::HIDE_ON, "Visible");
    let (r, resp) = ui.allocate_exact_size(vec2(23.0, 23.0), Sense::click());
    if c.onion { ui.painter().rect_filled(r, 8.0, theme::mix(theme::panel(), theme::select(), 0.3)); }
    icons::paint(ui.painter(), r.center(), 16.0, if c.onion { &ic::ONIONSKIN_ON } else { &ic::ONIONSKIN_OFF }, if c.onion { theme::select() } else if calm { asleep() } else { theme::soft() });
    if resp.on_hover_text("Onion skin on this layer").clicked() { c.onion = !c.onion }
    quiet(ui, &mut c.locked, calm, &ic::LOCKED, &ic::UNLOCKED, "Lock");
}
pub fn blend_combo(ui: &mut Ui, st: &mut Studio, obj: u32, w: f32) {
    let cur = st.project.graph.blend_of(obj);
    egui::ComboBox::from_id_salt(("blend", obj)).width(w).truncate()
        .selected_text(cur.map_or("(custom)", crate::node_fx::blend_name))
        .show_ui(ui, |ui| {
            if let Some(i) = crate::canvas::blend_list(ui, cur) {
                repeat::first(st, &format!("Blend mode {}", crate::node_fx::blend_name(i)), |st| st.project.graph.set_blend(obj, i), move |st| { let o = st.obj; st.project.graph.set_blend(o, i) })
            }
            if let Some(i) = crate::canvas::hovered_blend(ui) { crate::canvas::try_blend(ui, crate::canvas::BlendTry::Layer(obj, i)) }
        });
}

/// The layer's opacity on its header: set at the current frame, as the Properties panel does
/// (keyed when the channel is animated or auto key is on).
pub fn opacity_pill(ui: &mut Ui, st: &mut Studio, obj: u32, w: f32) {
    let (f, auto) = (st.frame as f32, st.prefs.auto_key);
    let Some(o) = st.project.object_mut(obj) else { return };
    let c = &mut o.channels[OPACITY];
    let mut v = c.base(f).round();
    let text = format!("{}%", c.eval(f).round() as i32);
    let resp = ui.add_enabled_ui(!c.locked, |ui| crate::widgets::pill(ui, &mut v, 0.0..=100.0, 100.0, w, &text, ink(c))).inner;
    if resp.changed() { c.put(f, v, auto) }
    resp.on_hover_text("Opacity of the layer
Drag to set, double-click for 100%").context_menu(|ui| if key_items(ui, c, f) { ui.close_menu() });
}
/// The colour a value is written in: orange once animated, pink while tried without a key.
pub fn ink(c: &crate::curve::Channel) -> Color32 {
    if c.held.is_some() { theme::held() } else if c.animated() { theme::select() } else { theme::text() }
}
/// The keyframes of a value, for the menu of a right click on it. True when one was chosen.
pub fn key_items(ui: &mut Ui, c: &mut crate::curve::Channel, f: f32) -> bool {
    if c.locked { ui.weak("Locked"); return false }
    if c.key_at(f).is_none() { if icons::labeled(ui, &ic::KEY_HLT, "Insert keyframe").clicked() { c.key_here(f); return true } }
    else if icons::labeled(ui, &ic::KEY_DEHLT, "Remove keyframe").clicked() { c.unkey(f); return true }
    if !c.keys.is_empty() && icons::labeled(ui, &ic::X, "Clear animation").on_hover_text("One value for the whole shot again: this one").clicked() { c.still(f); return true }
    false
}

/// Live view of the layer's effect nodes.
pub fn fx_badges(ui: &mut Ui, st: &mut Studio, obj: u32, compact: bool) {
    let fx = st.project.graph.chain(obj).map(|c| c.fx).unwrap_or_default();
    if !fx.is_empty() {
        let t = fx.len().to_string();
        let b = icons::button(ui, &ic::SHADERFX, &t).fill(theme::mix(theme::panel(), theme::select(), 0.28)).rounding(9.0);
        let resp = ui.add(b).on_hover_text("Effects of this layer");
        popover(ui, "fxpop", &resp, |ui| fx_popover(ui, st, &fx));
    }
    add_fx(ui, st, obj, compact);
}
/// Quick-effect button.
pub fn add_fx(ui: &mut Ui, st: &mut Studio, obj: u32, compact: bool) {
    let add = if compact { icons::btn(ui, &ic::ADD, "Quick effect") } else { let b = icons::button(ui, &ic::ADD, "FX"); ui.add(b).on_hover_text("Quick effect") };
    popover(ui, "fxadd", &add, |ui| {
        let addons = crate::node_fx::all().into_iter().filter(|k| matches!(k, crate::node_fx::Kind::Addon(_)) && !k.spec().inputs.is_empty());
        for k in QUICK.into_iter().chain(addons) {
            let b = icons::button(ui, k.icon(), k.spec().name).frame(false).min_size(vec2(200.0, 26.0));
            let mut r = ui.add(b);
            if let Some((_, t)) = k.note() { r = r.on_hover_text(t) }
            if r.clicked() {
                repeat::first(st, &format!("Add effect {}", k.spec().name), |st| { st.project.graph.add_fx(obj, k); }, move |st| { let o = st.obj; st.project.graph.add_fx(o, k); });
                ui.memory_mut(|m| m.close_popup());
            }
        }
    });
}

fn popover(ui: &Ui, id: &str, resp: &egui::Response, f: impl FnOnce(&mut Ui)) {
    let id = ui.id().with(id);
    if resp.clicked() { ui.memory_mut(|m| m.toggle_popup(id)) }
    // Interacting with sliders or colour values inside must not close the popover.
    egui::popup_above_or_below_widget(ui, id, resp, egui::AboveOrBelow::Above, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        ui.set_width(270.0);
        f(ui)
    });
}

/// Compact effect sliders; every parameter can be keyed from here.
pub fn fx_popover(ui: &mut Ui, st: &mut Studio, fx: &[u32]) {
    let f = st.frame as f32;
    let auto = st.prefs.auto_key;
    let mut del = None;
    for id in fx {
        let Some(n) = st.project.graph.node_mut(*id) else { continue };
        ui.push_id(id, |ui| {
            egui::Frame::none().fill(theme::panel()).rounding(10.0).inner_margin(8.0).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let mut on = !n.muted;
                    if icons::switch(ui, &mut on, &ic::HIDE_OFF, &ic::HIDE_ON, "Enable").clicked() { n.muted = !on }
                    icons::inline(ui, n.kind.icon());
                    ui.label(n.kind.spec().name);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icons::btn(ui, &ic::X, "Remove effect").clicked() { del = Some(*id) }
                    });
                });
                for c in &mut n.params { channel_row(ui, c, f, auto) }
            });
        });
    }
    if let Some(id) = del { st.project.graph.remove(id) }
}

/// One animatable channel: name, value, small key button on the right, slider below when the
/// range is bounded.
pub fn channel_row(ui: &mut Ui, c: &mut crate::curve::Channel, f: f32, auto: bool) {
    use crate::widgets::{self, Key as K};
    let state = if c.held.is_some() { K::Held } else if c.key_at(f).is_some() { K::Keyed } else if c.animated() { K::Animated } else { K::None };
    let mut v = c.base(f);
    let span = c.max - c.min;
    let name = c.name.clone();
    let shown = c.eval(f);
    let row = ui.add_enabled_ui(!c.locked, |ui| {
        if span <= 2000.0 { widgets::slider_full(ui, &name, &mut v, c.min..=c.max, false, Some(state)) } else {
            widgets::row(ui, &name, Some(state), |ui| ui.add_sized([70.0, 22.0], egui::DragValue::new(&mut v).max_decimals(2).speed(if span > 1e5 { 0.5 } else { 1.0 })).changed())
        }
    });
    let ((changed, key), area) = (row.inner, row.response.rect);
    if changed { c.put(f, v, auto) }
    if key && !c.locked {
        if state == K::Keyed { c.unkey(f) } else { c.key_here(f) }
    }
    // A right click anywhere on the line.
    let menu = ui.id().with(("value-menu", &name));
    if ui.rect_contains_pointer(area) && ui.input(|i| i.pointer.secondary_clicked()) {
        if let Some(q) = ui.input(|i| i.pointer.interact_pos()) { crate::popup::open(ui.ctx(), menu, q) }
    }
    crate::popup::show(ui.ctx(), menu, |ui| if key_items(ui, c, f) { crate::popup::close(ui) });
    if !c.modifiers.is_empty() { ui.label(egui::RichText::new(format!("With modifiers: {shown:.2}")).size(11.5).color(theme::dim())); }
}

/// Rounds the corners of a view already painted, with the colour of the panel around it: a clip is
/// always square.
fn round_corners(ui: &Ui, r: Rect) {
    const R: f32 = 10.0;
    const W: f32 = 8.0;
    if !r.is_positive() { return }
    // The stroke lies outside its rounded edge: only what it covers inside the view shows.
    ui.painter().with_clip_rect(r).rect_stroke(r, R, Stroke::new(W, theme::panel()));
}

pub fn xsheet(ui: &mut Ui, st: &mut Studio) {
    sane_cells(st);
    let frames = span(st);
    let rail = lanes(ui.ctx(), &st.project, false);
    let cols = rail.last().map_or(0.0, |l| l.at + l.size);
    let high = |w: f32| (w * 1.6).clamp(22.0, 48.0);
    let mut ch = high(st.sheet.cell_w);
    let mut seen = Rect::NOTHING;
    let mut area = egui::ScrollArea::both().id_salt("xs").auto_shrink(false);
    // A pinch: taller or shorter frames, the one between the fingers staying there.
    let (view, last) = (ui.available_rect_before_wrap(), ui.id().with("xs-offset"));
    if let Some(n) = st.view.nav.filter(|n| !n.fit && n.zoom != 1.0 && ui.rect_contains_pointer(view)) {
        let top = X_HEAD + X_LEAD - (n.middle.y - view.min.y);
        let f = (ui.data(|d| d.get_temp::<f32>(last)).unwrap_or(0.0) - top) / ch;
        st.sheet.cell_w = (ch * n.zoom).clamp(22.0, 48.0) / 1.6;
        sane_cells(st);
        ch = high(st.sheet.cell_w);
        area = area.vertical_scroll_offset((top + f * ch - n.shift.y).max(0.0));
        ui.input_mut(|i| i.smooth_scroll_delta.y = 0.0);
    }
    let out = area.show(ui, |ui| {
        seen = ui.clip_rect();
        let size = vec2(X_NUM + cols * X_COL + ui.available_width() * 0.5, X_HEAD + X_LEAD + frames as f32 * ch);
        let (r, resp) = ui.allocate_exact_size(size.max(ui.available_size()), Sense::click_and_drag());
        let groups = st.project.groups.clone();
        let cell = |c: usize, f: usize| {
            let item = if c == CAMERA { None } else if c >= GROUP { groups.get(c - GROUP).map(|g| Item::Group(g.obj)) } else { Some(Item::Layer(c)) };
            rail.iter().find(|l| Some(l.item) == item).filter(|l| l.size > 0.35).map_or(AWAY, |l| Rect::from_min_size(
                pos2(r.min.x + X_NUM + l.at * X_COL, r.min.y + X_HEAD + X_LEAD + f as f32 * ch), vec2(X_COL * l.size, ch)))
        };
        lines(ui, pos2(r.min.x + X_NUM, r.min.y + X_HEAD + X_LEAD), vec2(X_COL, ch), X_HEAD, false);
        let view = ui.clip_rect();
        let at = |p: Pos2| {
            let c = (p.x - r.min.x - X_NUM) / X_COL;
            let f = ((p.y - r.min.y - X_HEAD - X_LEAD) / ch).max(0.0) as usize;
            let ok = p.y > view.min.y + X_HEAD && p.x > view.min.x + X_NUM;
            let col = rail.iter().find(|l| c >= l.at && c < l.at + l.size).and_then(|l| match l.item { Item::Layer(c) => Some(c), _ => None });
            (col.filter(|_| ok), f)
        };
        grid(ui, st, &resp, frames, &cell, &at, false);
        beats(ui, pos2(r.min.x + X_NUM, r.min.y + X_HEAD + X_LEAD), ch, X_HEAD, false);
        reached(st, (ui.clip_rect().max.y - r.min.y - X_HEAD - X_LEAD) / ch);
        let clip = ui.clip_rect();
        let nums = Rect::from_min_size(clip.min, vec2(X_NUM, clip.height()));
        let body = Rect::from_min_max(pos2(nums.min.x, nums.min.y + X_HEAD), nums.max);
        let lane = Rect::from_min_max(pos2(body.max.x - LANE - 2.0, body.min.y), body.max);
        let p = ui.painter().with_clip_rect(nums);
        p.rect_filled(nums, 0.0, theme::layers());
        // The numbers and the onion strip on grounds of their own, the same as in the timeline.
        p.rect_filled(body, 0.0, theme::card());
        p.rect_filled(lane, 0.0, theme::panel());
        p.vline(lane.max.x - 0.5, lane.y_range(), Stroke::new(1.0_f32, theme::outline()));
        for f in 0..frames {
            let y = r.min.y + X_HEAD + X_LEAD + f as f32 * ch;
            if y + ch < body.min.y || y > body.max.y { continue }
            let q = p.with_clip_rect(body);
            // Across the onion strip only, clear of the numbers.
            if f % 6 == 0 { q.hline(lane.x_range(), y, Stroke::new(1.0_f32, theme::beat())); }
            let n = Rect::from_min_size(pos2(nums.min.x, y), vec2(X_NUM - LANE - 4.0, ch)).shrink2(vec2(2.0, 1.0));
            if f == st.frame { q.rect_filled(n, 8.0, theme::accent()); }
            q.text(n.center(), Align2::CENTER_CENTER, f + 1, FontId::proportional(12.0), if f == st.frame { theme::on_accent() } else if f == 0 || (f + 1) % 6 == 0 { theme::strong() } else { theme::dim() });
        }
        let nr = ui.interact(body, ui.id().with("nums"), Sense::click_and_drag());
        number_bar(st, &nr, |q| ((q.y - r.min.y - X_HEAD - X_LEAD) / ch).max(0.0) as usize);
        onion_lane(ui, st, lane, false, r.min.y + X_HEAD + X_LEAD, ch);
        // Room for more columns: short dividers, not a full grid.
        let end = r.min.x + X_NUM + cols * X_COL;
        let mut x = end;
        let hp = ui.painter().with_clip_rect(Rect::from_min_max(pos2(clip.min.x + X_NUM, clip.min.y), pos2(clip.max.x, clip.min.y + X_HEAD)));
        hp.rect_filled(Rect::from_min_max(pos2(end, clip.min.y), pos2(clip.max.x, clip.min.y + X_HEAD)), 0.0, theme::mix(theme::layers(), theme::frames(), 0.55));
        while x < clip.max.x + X_COL && x < end + 400.0 * X_COL {
            hp.vline(x, clip.min.y + X_HEAD * 0.28..=clip.min.y + X_HEAD * 0.78, Stroke::new(1.0_f32, theme::outline()));
            x += X_COL;
        }
        // headers, pinned to the top
        over_layers(ui, st, Rect::from_min_max(pos2(clip.min.x + X_NUM, clip.min.y), pos2(clip.max.x, clip.min.y + X_HEAD)));
        let count = (st.project.columns.len(), st.project.groups.len());
        for l in &rail {
            let hr = Rect::from_min_size(pos2(r.min.x + X_NUM + l.at * X_COL, clip.min.y), vec2(X_COL - 1.0, X_HEAD));
            let vis = hr.intersect(Rect::from_min_max(pos2(clip.min.x + X_NUM, clip.min.y), clip.max));
            let vis = Rect::from_min_max(vis.min, pos2(vis.max.x.min(hr.min.x + X_COL * l.size), vis.max.y));
            if !vis.is_positive() || (st.project.columns.len(), st.project.groups.len()) != count { continue }
            if l.depth > 0 { ui.painter().with_clip_rect(vis).rect_filled(hr, 0.0, theme::layers()); }
            let c = match l.item {
                Item::Layer(c) => c,
                Item::Group(g) => {
                    ui.painter().with_clip_rect(vis).rect_filled(hr, 0.0, theme::layers());
                    let mut gu = ui.new_child(egui::UiBuilder::new().max_rect(hr).id_salt(("xg", g)));
                    gu.set_clip_rect(vis);
                    group_header(&mut gu, st, hr.shrink2(vec2(2.0, 2.0)), g, false);
                    continue;
                }
            };
            let kind = st.project.levels.get(&st.project.columns[c].level).map(|l| l.kind);
            let vp = ui.painter().with_clip_rect(vis);
            vp.rect_filled(hr, 0.0, theme::layers());
            if l.depth > 0 { vp.rect_filled(Rect::from_min_size(hr.min, vec2(hr.width(), 2.0)), 0.0, group_ink()); }
            let obj = st.project.columns[c].obj;
            let bg = ui.interact(vis, ui.id().with(("xh", obj)), Sense::click_and_drag());
            let mut hu = ui.new_child(egui::UiBuilder::new().max_rect(hr));
            hu.set_clip_rect(vis);
            let card = hr.shrink2(vec2(2.0, 2.0));
            let fg = column_fill(&hu, st, card, c, bg.hovered());
            bg.context_menu(|ui| { if !selected_layers(st).contains(&obj) { pick_layer(st, c, false, false) } column_menu(ui, st, c) });
            if st.project.columns.get(c).is_none_or(|x| x.obj != obj) { break }
            // What it is, what is on, how it is laid over the others.
            let mut band = head_line(&mut hu, card, X_BAND / 2.0);
            if st.col == c && fg == theme::on_accent() { icons::on_accent(&mut band) }
            if st.project.columns[c].clip.is_some() { movie_icon(&mut band) } else if let Some(k) = kind { kind_icon(&mut band, k) }
            let name = Rect::from_min_max(pos2(band.cursor().min.x + 2.0, card.min.y + 2.0), pos2(card.max.x - 5.0, card.min.y + X_BAND - 2.0));
            let ink = if st.project.columns[c].visible { fg } else { fg.gamma_multiply(0.55) };
            band.push_id(("xhn", obj), |ui| name_cell(ui, st, obj, name, ink));
            head_line(&mut hu, card, X_LINES[0]).push_id(("xhs", obj), |ui| { switches(ui, st, c, true); head_fx(ui, st, obj) });
            head_line(&mut hu, card, X_LINES[1]).push_id(("xhb", obj), |ui| {
                head_blend(ui, st, obj, ui.available_width() - 42.0);
                opacity_pill(ui, st, obj, 39.0);
            });
            layer_input(&mut hu, st, &bg, hr, obj, name, false);
        }
    });
    ui.data_mut(|d| d.insert_temp(last, out.state.offset.y));
    round_corners(ui, seen);
    drop_layers(st);
}

/// The frame numbers: a click or a drag moves the playhead, a right click sets the play range.
fn number_bar(st: &mut Studio, r: &egui::Response, frame: impl Fn(Pos2) -> usize) {
    if r.hovered() { if let Some(q) = r.ctx.input(|i| i.pointer.button_pressed(PointerButton::Secondary).then(|| i.pointer.interact_pos()).flatten()) { st.sheet.ruler_frame = frame(q) } }
    if r.ctx.input(|i| i.pointer.primary_down()) { scrub(st, r, frame) }
    r.context_menu(|ui| range_menu(ui, st));
}
/// Play from this frame. An end that would come before it goes to the end of the scene.
pub fn set_start(st: &mut Studio, f: usize) {
    let (_, b) = st.project.play_range();
    st.project.range = Some((f, if b > f { b } else { f.max(st.project.len() - 1) }));
}
/// Play up to this frame. A start that would come after it goes back to the first frame.
pub fn set_end(st: &mut Studio, f: usize) {
    let (a, _) = st.project.play_range();
    st.project.range = Some((if a < f { a } else { 0 }, f));
}
fn range_menu(ui: &mut Ui, st: &mut Studio) {
    let f = st.sheet.ruler_frame;
    ui.label(egui::RichText::new(format!("Frame {}", f + 1)).size(11.0).color(theme::dim()));
    let mut hit = true;
    if icons::labeled(ui, &ic::REW, "Set Start here").clicked() { set_start(st, f) }
    else if icons::labeled(ui, &ic::FF, "Set End here").clicked() { set_end(st, f) }
    else { hit = false }
    if let Some(s) = st.sheet.sel.filter(|s| s.b > s.a) {
        if icons::labeled(ui, &ic::PREVIEW_RANGE, &format!("Selected frames ({} to {})", s.a + 1, s.b + 1)).clicked() { st.project.range = Some((s.a, s.b)); hit = true }
    }
    ui.separator();
    let n = st.project.len();
    ui.add_enabled_ui(st.project.range.is_some(), |ui| {
        if icons::labeled(ui, &ic::FILE_REFRESH, &format!("Auto range (1 to {n})")).on_hover_text("Play the whole scene, and follow its length as it changes").clicked() { st.project.range = None; hit = true }
    });
    if hit { ui.close_menu() }
}
/// Pin a frame's onion skin, shown wherever the playhead goes, or unpin it.
pub fn toggle_pin(st: &mut Studio, f: usize) {
    let v = &mut st.view;
    if let Some(i) = v.onion_fixed.iter().position(|x| *x == f) { v.onion_fixed.remove(i); return }
    v.onion_fixed.push(f);
    v.onion = true;
    // A pin without any layer showing its onion skin would seem broken.
    if !(0..st.project.columns.len()).any(|c| st.project.skinned(c)) { if let Some(c) = st.project.columns.get_mut(st.col) { c.onion = true } }
}
fn scrub(st: &mut Studio, r: &egui::Response, frame: impl Fn(Pos2) -> usize) {
    if let (true, Some(p)) = (r.dragged() || r.is_pointer_button_down_on(), r.interact_pointer_pos()) {
        st.stop();
        st.frame = frame(p).min(st.project.len() + 500);
    }
}

/// Where a key is drawn in its cell.
fn key_pos(r: Rect, horizontal: bool) -> Pos2 { if horizontal { pos2(r.center().x, r.max.y - 8.5) } else { pos2(r.max.x - 14.0, r.center().y) } }
fn diamond(p: &egui::Painter, c: Pos2, selected: bool) {
    let d = if selected { 5.5 } else { 4.2 };
    let (fill, line) = if selected { (Color32::WHITE, theme::select()) } else { (theme::select(), Color32::BLACK) };
    p.add(egui::Shape::convex_polygon(soft_diamond(c, d), fill, Stroke::new(if selected { 2.0 } else { 1.0_f32 }, line)));
}
/// A diamond with rounded corners.
pub fn soft_diamond(c: Pos2, d: f32) -> Vec<Pos2> {
    let r = d * 0.32;
    let mut v = vec![];
    for k in 0..4 {
        // Corner k sits at angle k·90° (right, down, left, up); its arc spans ±45° around it.
        let a = k as f32 * std::f32::consts::FRAC_PI_2;
        let inner = c + vec2(a.cos(), a.sin()) * (d - r * std::f32::consts::SQRT_2);
        for s in 0..=4 {
            let t = a - std::f32::consts::FRAC_PI_4 + s as f32 / 4.0 * std::f32::consts::FRAC_PI_2;
            v.push(inner + vec2(t.cos(), t.sin()) * r);
        }
    }
    v
}
/// Key under the pointer: column (or CAMERA), object and frame.
fn hit_key(st: &Studio, p: Pos2, cell: CellRect, f: usize, horizontal: bool) -> Option<(usize, u32, usize)> {
    let rows = (0..st.project.columns.len()).map(|c| (c, st.project.columns[c].obj)).chain(horizontal.then_some((CAMERA, st.project.camera))).chain(st.project.groups.iter().enumerate().map(|(i, g)| (GROUP + i, g.obj)));
    rows.flat_map(|(c, o)| (f.saturating_sub(1)..=f + 1).map(move |f| (c, o, f)))
        .find(|(c, o, f)| key_pos(cell(*c, *f), horizontal).distance(p) < (cell(*c, *f).width() * 0.5).clamp(6.5, 9.0) && st.project.object(*o).is_some_and(|x| x.has_key(*f as f32)))
}
fn keys_in(st: &Studio, obj: u32, a: usize, b: usize) -> BTreeSet<(u32, i32)> {
    st.project.object(obj).map_or(BTreeSet::new(), |o| (a..=b).filter(|f| o.has_key(*f as f32)).map(|f| (obj, f as i32)).collect())
}
/// Start moving the selection. Cells come along when the press was on a selected frame range.
fn pick_up(st: &mut Studio, with_cells: bool) {
    let objs: BTreeSet<u32> = st.sheet.keys.iter().map(|k| k.0).collect();
    let channels = objs.into_iter().filter_map(|o| Some((o, st.project.object(o)?.channels.clone()))).collect();
    let cells = st.sheet.sel.filter(|_| with_cells).and_then(|s| {
        let mut v = vec![];
        for col in s.cols() {
            let c = st.project.columns.get(col)?;
            if c.clip.is_some() { continue }
            // Virtual frames have nothing of their own to move.
            if (s.a..=s.b).any(|f| c.slot(f).is_virtual()) || st.project.frozen(col) { return None }
            v.push((col, c.cells.clone(), c.slot(s.a).stored(), c.slot(s.b).stored()));
        }
        (!v.is_empty()).then_some(v)
    });
    let all = st.project.columns.iter().map(|c| c.cells.clone()).collect();
    let levels = if cells.is_some() { st.project.levels.iter().map(|(k, l)| (*k, l.drawings.clone())).collect() } else { vec![] };
    st.sheet.snap = Some(Snap { channels, keys: st.sheet.keys.clone(), cells, sel: st.sheet.sel, frame: st.frame, all, levels, col: st.col });
}
fn put_back(st: &mut Studio) {
    let Some(n) = st.sheet.snap.take() else { return };
    for (o, ch) in &n.channels { if let Some(x) = st.project.object_mut(*o) { x.channels = ch.clone() } }
    if n.cells.is_some() {
        for (c, cells) in st.project.columns.iter_mut().zip(&n.all) { c.cells = cells.clone() }
        for (k, d) in &n.levels { if let Some(l) = st.project.levels.get_mut(k) { l.drawings = d.clone() } }
        if st.col != n.col { st.select_column(n.col) }
    }
    (st.sheet.keys, st.sheet.sel, st.frame) = (n.keys.clone(), n.sel, n.frame);
    st.sheet.snap = Some(n);
}
/// Show the picked-up selection moved by a number of frames. Whatever is there gives way, and
/// comes back if the pointer moves on.
/// Cells can go to another column of the same kind of level: their drawings go along.
/// Several columns move together, each by `dcol` columns.
fn carry(st: &mut Studio, by: i64, dcol: Option<i64>) {
    put_back(st);
    let Some(n) = st.sheet.snap.take() else { return };
    let first = n.keys.iter().map(|k| k.1 as i64).chain(n.cells.iter().flatten().map(|c| c.2 as i64)).min().unwrap_or(0);
    let by = by.max(-first);
    for (obj, _) in &n.channels {
        let Some(o) = st.project.object_mut(*obj) else { continue };
        for c in o.channels.iter_mut().filter(|c| !c.locked) {
            let moving = |f: f32| n.keys.contains(&(*obj, f.round() as i32));
            let (mut go, mut stay): (Vec<_>, Vec<_>) = c.keys.drain(..).partition(|k| moving(k.frame));
            for k in &mut go { k.frame += by as f32 }
            stay.retain(|s| !go.iter().any(|g| (g.frame - s.frame).abs() < 0.5));
            c.keys = stay.into_iter().chain(go).collect();
            c.refresh();
        }
    }
    st.sheet.keys = n.keys.iter().map(|k| (k.0, k.1 + by as i32)).collect();
    let mut moved = 0i64;
    if let Some(list) = &n.cells {
        let kind = |p: &Project, c: i64| (c >= 0).then(|| p.columns.get(c as usize)).flatten().filter(|c| c.clip.is_none()).and_then(|c| p.levels.get(&c.level)).map(|l| l.kind);
        // Every column must land on a column of its own kind, or none moves sideways.
        let d = dcol.unwrap_or(0);
        let ok = d != 0 && list.iter().all(|(col, ..)| { let t = *col as i64 + d; kind(&st.project, t).is_some() && kind(&st.project, t) == kind(&st.project, *col as i64) && !st.project.frozen(t as usize) });
        moved = if ok { d } else { 0 };
        // Lift every run first, so that runs passing over each other do not collide.
        let runs: Vec<(usize, usize, Vec<Option<u32>>, usize)> = list.iter().map(|(col, cells, a, b)| {
            let run: Vec<Option<u32>> = (*a..=*b).map(|i| cells.get(i).copied().flatten()).collect();
            if let Some(c) = st.project.columns.get_mut(*col) { for i in *a..=*b { if i < c.cells.len() { c.cells[i] = None } } }
            (*col, (*col as i64 + moved) as usize, run, *a)
        }).collect();
        for (col, target, run, a) in runs {
            // Another column draws from another level: the drawings are shared into it, as new numbers.
            let run = if target == col { run } else {
                let (from, into) = (st.project.columns[col].level, st.project.columns[target].level);
                let mut map = std::collections::BTreeMap::new();
                run.into_iter().map(|v| v.map(|n| if n == STOP { STOP } else {
                    *map.entry(n).or_insert_with(|| {
                        let d = st.project.levels.get(&from).and_then(|l| l.drawings.get(&n)).cloned();
                        let l = st.project.levels.get_mut(&into);
                        match (d, l) { (Some(d), Some(l)) => { let k = l.next_number(); l.drawings.insert(k, d); k } _ => STOP }
                    })
                })).collect()
            };
            let at = (a as i64 + by).max(0) as usize;
            if let Some(c) = st.project.columns.get_mut(target) { for (k, v) in run.into_iter().enumerate() { if v.is_some() { c.set(at + k, v) } } }
        }
    }
    let shift = |c: usize| (c as i64 + moved).max(0) as usize;
    if let Some(s) = n.sel { st.sheet.sel = Some(Sel { col: shift(s.col), to: shift(s.to), a: (s.a as i64 + by).max(0) as usize, b: (s.b as i64 + by).max(0) as usize }) }
    if moved != 0 { let t = shift(n.col); if t != st.col { st.select_column(t) } }
    st.frame = (n.frame as i64 + by).max(0) as usize;
    st.sheet.snap = Some(n);
}
/// Delete or Backspace: what was selected last goes. On the canvas, the selected strokes or
/// pixels; in the sheets, keys and frames; after a click on a header, the layers or the group.
pub fn delete_selection(st: &mut Studio) {
    if st.view.hover && crate::canvas::has_selection(st) { return repeat::run(st, "Delete the selection", crate::canvas::delete) }
    let cells = st.sheet.sel.is_some() || !st.sheet.keys.is_empty();
    if cells && !st.sheet.layer_focus {
        return repeat::run(st, if st.sheet.sel.is_some() { "Clear frames" } else { "Delete keys" }, |st| {
            if !st.sheet.keys.is_empty() { delete_keys(st) }
            if st.sheet.sel.is_some() { clear(st) }
        });
    }
    if !st.sheet.layer_focus || st.view.hover { return }
    repeat::run(st, "Delete layers", delete_layers)
}
/// The active group with what it holds, or the selected layers, go.
pub fn delete_layers(st: &mut Studio) {
    if st.project.group(st.obj).is_some() {
        let g = st.obj;
        keep_active(st, |p| p.remove_group(g));
    } else {
        if selected_layers(st).is_empty() { return }
        let c = st.col;
        return remove_selected_layers(st, c);
    }
    st.sheet.layers.clear();
    st.sheet.layer_focus = false;
    let left = st.project.columns.len();
    if left > 0 { st.select_column(st.col.min(left - 1)) } else { st.col = 0; st.obj = st.project.camera }
}
/// The selected layers go; the layer below `col` becomes the active one.
fn remove_selected_layers(st: &mut Studio, col: usize) {
    for o in selected_layers(st) { if let Some(c) = st.project.column_of(o) { st.project.remove_column(c) } }
    st.sheet.layers.clear();
    st.sheet.layer_focus = false;
    st.sheet.sel = None;
    st.sheet.loop_open = None;
    let left = st.project.columns.len();
    if left > 0 { st.select_column(col.saturating_sub(1).min(left - 1)) } else { st.col = 0; st.obj = st.project.camera }
}
pub fn delete_keys(st: &mut Studio) {
    for (o, f) in std::mem::take(&mut st.sheet.keys) {
        if let Some(o) = st.project.object_mut(o) { for c in o.channels.iter_mut().filter(|c| !c.locked) { c.keys.retain(|k| k.frame.round() as i32 != f); c.refresh() } }
    }
}

type CellRect<'a> = &'a dyn Fn(usize, usize) -> Rect;
type CellAt<'a> = &'a dyn Fn(Pos2) -> (Option<usize>, usize);

/// Background of the frames: full lines between layers, and inside each layer one tick per frame
/// spanning 70 % of it.They do not depend on layers: an
/// empty scene shows the same timing structure.
fn lines(ui: &Ui, origin: Pos2, step: egui::Vec2, top: f32, horizontal: bool) {
    let clip = ui.clip_rect();
    let r = Rect::from_min_max(pos2(clip.min.x, clip.min.y + top), clip.max);
    let p = ui.painter().with_clip_rect(r);
    p.rect_filled(r, 0.0, theme::frames());
    let (fine, strong) = (Stroke::new(1.0_f32, theme::tick()), Stroke::new(1.0_f32, theme::beat()));
    let rule = Stroke::new(1.0_f32, theme::row());
    // At most a few thousand cells each way, whatever the clip says (it can be huge or infinite
    // for a frame while panels are laid out) and however small the step.
    let span = |lo: f32, hi: f32, o: f32, s: f32| {
        if !(s > 0.5) || !lo.is_finite() || !hi.is_finite() { return (0, 0) }
        let a = ((lo - o) / s).floor().max(0.0) as usize;
        (a, (((hi - o) / s).ceil().max(0.0) as usize).min(a + 4000))
    };
    let (xs, ys) = (span(r.min.x, r.max.x, origin.x, step.x), span(r.min.y, r.max.y, origin.y, step.y));
    let (frames, rows) = if horizontal { (xs, ys) } else { (ys, xs) };
    let (fs, rs) = if horizontal { (step.x, step.y) } else { (step.y, step.x) };
    let at = |row: f32, frame: f32| if horizontal { pos2(origin.x + frame * fs, origin.y + row * rs) } else { pos2(origin.x + row * rs, origin.y + frame * fs) };
    let pad = rs * 0.15;
    for row in rows.0..=rows.1 {
        let e = at(row as f32, 0.0);
        if horizontal { p.hline(r.x_range(), e.y, rule); } else { p.vline(e.x, r.y_range(), rule); }
        for f in frames.0..=frames.1 {
            if f % 6 == 0 { continue }
            let a = at(row as f32, f as f32);
            if horizontal { p.vline(a.x, a.y + pad..=a.y + rs - pad, fine); } else { p.hline(a.x + pad..=a.x + rs - pad, a.y, fine); }
        }
    }
    // Beats: a solid line before frame 1 and after every 6th frame (6, 12, 18…), across everything.
    for f in frames.0..=frames.1 {
        if f % 6 != 0 { continue }
        let a = at(0.0, f as f32);
        if horizontal { p.vline(a.x, r.y_range(), strong); } else { p.hline(r.x_range(), a.y, strong); }
    }
}
/// The beat lines again, faintly, over the cells, so the timing reads through exposed drawings too.
fn beats(ui: &Ui, origin: Pos2, step: f32, top: f32, horizontal: bool) {
    let clip = ui.clip_rect();
    let r = Rect::from_min_max(pos2(clip.min.x, clip.min.y + top), clip.max);
    let p = ui.painter().with_clip_rect(r);
    let s = Stroke::new(1.0_f32, theme::veil(22));
    let (lo, hi, o) = if horizontal { (r.min.x, r.max.x, origin.x) } else { (r.min.y, r.max.y, origin.y) };
    if !(step > 0.5) || !lo.is_finite() || !hi.is_finite() { return }
    let first = (((lo - o) / step / 6.0).floor().max(0.0) as usize) * 6;
    let mut f = first;
    while o + f as f32 * step <= hi && f < first + 24000 {
        let v = o + f as f32 * step;
        if horizontal { p.vline(v, r.y_range(), s); } else { p.hline(r.x_range(), v, s); }
        f += 6;
    }
}

fn grid(ui: &mut Ui, st: &mut Studio, resp: &egui::Response, frames: usize, cell: CellRect, at: CellAt, horizontal: bool) {
    let p = ui.painter().clone();
    let clip = ui.clip_rect();
    let sel = st.sheet.sel;
    let hover = resp.hover_pos();
    for (ci, c) in st.project.columns.iter().enumerate() {
        let obj = st.project.object(c.obj);
        let vector = st.project.levels.get(&c.level).is_some_and(|l| l.kind == LevelKind::Vector);
        let end = c.len();
        if let Some(v) = &c.clip {
            let r = cell(ci, v.start).union(cell(ci, v.start + v.len(st.project.fps) - 1));
            let r = Rect::from_min_max(r.min + vec2(0.5, 1.0), r.max - if horizontal { vec2(0.5, 2.0) } else { vec2(2.0, 1.0) });
            let vis = r.intersect(clip);
            if vis.is_positive() {
                let ink = Color32::from_rgb(0xb4, 0x8b, 0xe8);
                let lost = !v.path.exists();
                p.rect_filled(r, CORNER, theme::mix(theme::frames(), if lost { Color32::from_rgb(0xd0, 0x50, 0x50) } else { ink }, 0.42));
                let q = p.with_clip_rect(vis);
                let name = v.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                icons::paint(&q, vis.min + vec2(14.0, 14.0), 15.0, &ic::LOCKED, theme::mix(ink, theme::strong(), 0.5));
                q.text(vis.min + vec2(26.0, 14.0), Align2::LEFT_CENTER, if lost { format!("{name} not found") } else { name }, FontId::proportional(11.5), theme::strong());
            }
        }
        for f in 0..frames {
            let r = cell(ci, f);
            if !clip.intersects(r) { continue }
            let inner = Rect::from_min_max(r.min + vec2(0.5, 1.0), r.max - if horizontal { vec2(0.5, 2.0) } else { vec2(2.0, 1.0) });
            let slot = c.slot(f);
            let shown = c.cell(f);
            let raw = c.raw(f);
            // A drawing and the frames that hold it read as one rounded block.
            let starts = |f: usize| c.raw(f).is_some() || f == 0 || c.cell(f) != c.cell(f - 1) || c.slot(f).is_virtual() != c.slot(f - 1).is_virtual();
            let (head, tail) = (starts(f), starts(f + 1));
            let k = CORNER.min(inner.width() / 2.0).min(inner.height() / 2.0);
            let round = |a: bool, b: bool| {
                let (a, b) = (if a { k } else { 0.0 }, if b { k } else { 0.0 });
                if horizontal { egui::Rounding { nw: a, sw: a, ne: b, se: b } } else { egui::Rounding { nw: a, ne: a, sw: b, se: b } }
            };
            // Blocks are continuous along the time axis.
            let block = if horizontal { Rect::from_min_max(pos2(if head { inner.min.x } else { r.min.x }, inner.min.y), pos2(if tail { inner.max.x } else { r.max.x }, inner.max.y)) }
                else { Rect::from_min_max(pos2(inner.min.x, if head { inner.min.y } else { r.min.y }), pos2(inner.max.x, if tail { inner.max.y } else { r.max.y })) };
            if shown.is_some() {
                let dim = if f >= end { 0.55 } else { 1.0 };
                let hold = match (slot.is_virtual(), vector) {
                    (true, _) => theme::pick([0x4d, 0x41, 0x63], [0xd8, 0xcd, 0xee]), (_, true) => theme::pick([0x38, 0x43, 0x4b], [0xc3, 0xd5, 0xe1]), _ => theme::pick([0x34, 0x4b, 0x38], [0xc2, 0xdc, 0xc6]),
                };
                p.rect_filled(block, round(head, tail), hold.gamma_multiply(dim));
                if raw.is_some_and(|n| n != STOP) && !slot.is_virtual() {
                    p.rect_filled(inner, round(true, true), if vector { theme::pick([0x62, 0x82, 0x96], [0x8f, 0xb4, 0xca]) } else { theme::pick([0x55, 0x86, 0x5c], [0x8c, 0xbf, 0x94]) });
                }
            }
            if sel.is_some_and(|s| s.has(ci, f)) {
                let s = sel.unwrap_or(Sel { col: 0, to: 0, a: 0, b: 0 });
                // A light tint: the exposures underneath stay readable. The outline is drawn once
                // around the whole range below.
                p.rect_filled(if horizontal { r.shrink2(vec2(0.0, 1.0)) } else { r.shrink2(vec2(1.0, 0.0)) }, round(f == s.a, f == s.b), sel_fill());
            }
            let first = raw.is_some() || (slot.is_virtual() && (f == 0 || c.cell(f - 1) != shown));
            if raw == Some(STOP) && !slot.is_virtual() {
                p.line_segment([inner.left_top() + vec2(3.0, 5.0), inner.right_bottom() - vec2(3.0, 5.0)], Stroke::new(1.0_f32, theme::dim()));
            } else if let (Some(n), true) = (shown, first) {
                let col = if slot.is_virtual() { theme::tone(Color32::from_rgb(0xb9, 0x9d, 0xe0)) } else { theme::strong() };
                if horizontal && r.width() < 24.0 { p.circle_filled(inner.center(), 3.6, if slot.is_virtual() { col } else { Color32::BLACK }); }
                else { p.text(inner.center(), Align2::CENTER_CENTER, n, FontId::proportional(12.0), col); }
            }
            if obj.is_some_and(|o| o.has_key(f as f32)) {
                diamond(&p, key_pos(r, horizontal), st.sheet.keys.contains(&(c.obj, f as i32)));
            }
        }
        for (li, l) in c.loops.iter().enumerate() {
            let a = c.exposed(l.start);
            let b = a + l.len() - 1;
            let open = st.sheet.loop_open == Some((ci, li));
            let purple = if open { theme::select() } else { theme::tone(Color32::from_rgb(0xc0, 0x8c, 0xff)) };
            bracket(&p, cell(ci, a), cell(ci, b), purple, horizontal, 2.0);
            // Grips at both ends of the source frames and at the end of the repetitions, shown
            // while the pointer is over the loop or one of them is dragged.
            let rep = b + l.virtual_len();
            let dragged = matches!(st.sheet.drag, Some(Drag::LoopEdge { col, lp, .. }) if (col, lp) == (ci, li));
            let over = hover.filter(|h| cell(ci, a).union(cell(ci, rep)).expand(GRIP_REACH).contains(*h));
            if dragged || over.is_some() {
                let hot = over.and_then(|h| edge(st, h, cell, horizontal)).filter(|e| (e.0, e.1) == (ci, li)).map(|e| e.2);
                let held = match st.sheet.drag { Some(Drag::LoopEdge { col, lp, grip }) if (col, lp) == (ci, li) => Some(grip), _ => None };
                let lit = |g: Grip| if hot == Some(g) || held == Some(g) { theme::strong() } else { purple };
                grip(&p, cell(ci, a), false, horizontal, 0.0, lit(Grip::Start));
                grip(&p, cell(ci, b), true, horizontal, if l.virtual_len() == 0 { -2.0 } else { 0.0 }, lit(Grip::End));
                // No repetition yet: the grip that makes them sits just past the source.
                grip(&p, cell(ci, rep), true, horizontal, if l.virtual_len() == 0 { 4.0 } else { 0.0 }, if hot == Some(Grip::Repeat) || held == Some(Grip::Repeat) { theme::strong() } else { theme::tone(Color32::from_rgb(0xd9, 0xc0, 0xff)) });
            }
            if l.virtual_len() > 0 {
                let e = cell(ci, b + l.virtual_len());
                bracket(&p, cell(ci, b + 1), e, if theme::light() { purple.gamma_multiply(0.35) } else { Color32::from_rgba_unmultiplied(0xc0, 0x8c, 0xff, 90) }, horizontal, 1.0);
                let txt = l.label();
                icons::paint(&p, cell(ci, b + 1).min + vec2(10.0, 9.0), 14.0, if l.ping_pong { &ic::ARROW_LEFTRIGHT } else { &ic::FILE_REFRESH }, theme::tone(Color32::from_rgb(0xd9, 0xc0, 0xff)));
                p.text(cell(ci, b + 1).min + vec2(19.0, 2.0), Align2::LEFT_TOP, txt, FontId::proportional(11.0), theme::tone(Color32::from_rgb(0xd9, 0xc0, 0xff)));
            }
        }
    }
    // Groups: one bar over everything they hold, and their own keys.
    for (i, g) in st.project.groups.iter().enumerate() {
        let row = cell(GROUP + i, 0);
        if row == AWAY { continue }
        let m = st.project.members(g.obj);
        let fps = st.project.fps;
        let start = m.iter().filter_map(|c| { let c = &st.project.columns[*c]; match &c.clip { Some(v) => Some(v.start), None => c.cells.iter().position(|x| x.is_some()).map(|s| c.exposed(s)) } }).min();
        let end = m.iter().map(|c| { let c = &st.project.columns[*c]; c.clip.as_ref().map_or(c.len(), |v| v.start + v.len(fps)) }).max().unwrap_or(0);
        if let Some(a) = start.filter(|a| end > *a) {
            let r = cell(GROUP + i, a).union(cell(GROUP + i, end - 1));
            let bar = if horizontal { r.shrink2(vec2(0.5, r.height() * 0.32)) } else { r.shrink2(vec2(r.width() * 0.38, 0.5)) };
            p.rect_filled(bar, (bar.height().min(bar.width()) / 2.0).min(5.0), theme::mix(theme::frames(), group_ink(), if g.visible { 0.5 } else { 0.2 }));
        }
        if let Some(o) = st.project.object(g.obj) {
            let keys: BTreeSet<usize> = o.channels.iter().flat_map(|c| c.keys.iter().map(|k| k.frame.max(0.0).round() as usize)).collect();
            for f in keys { let r = cell(GROUP + i, f); if clip.intersects(r) { diamond(&p, key_pos(r, horizontal), st.sheet.keys.contains(&(g.obj, f as i32))) } }
        }
    }
    if let Some(s) = sel.filter(|s| s.col < st.project.columns.len()) {
        // One crisp outline round every selected layer and frame.
        let hi = (*s.cols().end()).min(st.project.columns.len() - 1);
        let span = s.cols().filter(|c| *c <= hi).fold(Rect::NOTHING, |r, c| r.union(cell(c, s.a)).union(cell(c, s.b)));
        let last = cell(s.col, s.b);
        p.rect_stroke(span.shrink(0.75), corner(last), Stroke::new(1.5_f32, theme::strong()));
    }
    // The exposure handle lengthens one layer's hold: on a selection of one layer.
    if let Some(s) = sel.filter(|s| s.single() && s.col < st.project.columns.len()) {
        let last = cell(s.col, s.b);
        let h = handle(last, horizontal);
        let hot = resp.hover_pos().is_some_and(|q| handle_hit(last, horizontal).contains(q)) || matches!(st.sheet.drag, Some(Drag::Expose { .. }));
        p.rect(h, (h.width().min(h.height()) / 2.0).min(5.0), if hot { theme::strong() } else { theme::select() }, Stroke::new(1.0_f32, Color32::from_gray(0x18)));
    }
    if st.col < st.project.columns.len() && cell(st.col, st.frame) != AWAY {
        let q = cell(st.col, st.frame).shrink(1.0);
        p.rect_stroke(q, corner(q), Stroke::new(1.5_f32, theme::accent_hot()));
    }
    grid_input(ui, st, resp, cell, at, horizontal);
}

/// Corner radius of a cell: the playhead's, limited by the cell itself.
fn corner(r: Rect) -> f32 { CORNER.min(r.width() / 2.0).min(r.height() / 2.0) }
/// Exposure handle at the end of the selection: a fixed share of the frame at every zoom.
fn handle(r: Rect, horizontal: bool) -> Rect {
    if horizontal {
        let w = (r.width() * 0.3).max(3.0);
        Rect::from_center_size(pos2(r.max.x - w * 0.5 - r.width() * 0.05, r.center().y), vec2(w, r.height() * 0.62))
    } else {
        let h = (r.height() * 0.3).max(3.0);
        Rect::from_center_size(pos2(r.center().x, r.max.y - h * 0.5 - r.height() * 0.05), vec2(r.width() * 0.4, h))
    }
}
/// What can be grabbed: zoomed out, it reaches a little past the end of the frame.
fn handle_hit(r: Rect, horizontal: bool) -> Rect {
    let h = handle(r, horizontal);
    if horizontal { Rect::from_min_max(pos2(h.min.x - 1.0, r.min.y), pos2(r.max.x.max(h.min.x + 9.0), r.max.y)) }
    else { Rect::from_min_max(pos2(r.min.x, h.min.y - 1.0), pos2(r.max.x, r.max.y.max(h.min.y + 9.0))) }
}

/// Rounded outline around a run of cells, with stronger ends along time.
fn bracket(p: &egui::Painter, a: Rect, b: Rect, c: Color32, horizontal: bool, w: f32) {
    let r = a.union(b).shrink(1.0);
    let k = corner(a.shrink(1.0));
    p.rect_stroke(r, k, Stroke::new(w * 0.5, c));
    for start in [true, false] {
        let e = match (horizontal, start) {
            (true, true) => Rect::from_min_max(r.min, pos2(r.min.x + k, r.max.y)), (true, false) => Rect::from_min_max(pos2(r.max.x - k, r.min.y), r.max),
            (false, true) => Rect::from_min_max(r.min, pos2(r.max.x, r.min.y + k)), (false, false) => Rect::from_min_max(pos2(r.min.x, r.max.y - k), r.max),
        };
        p.with_clip_rect(e.expand(w).intersect(p.clip_rect())).rect_stroke(r, k, Stroke::new(w, c));
    }
}

/// A grip: a short bar across the end (or start) of a cell, `out` points further along time.
fn grip(p: &egui::Painter, r: Rect, end: bool, horizontal: bool, out: f32, c: Color32) {
    let r = r.shrink(1.0);
    let g = if horizontal {
        Rect::from_center_size(pos2(if end { r.max.x } else { r.min.x } + out, r.center().y), vec2(4.0, r.height() * 0.62))
    } else {
        Rect::from_center_size(pos2(r.center().x, if end { r.max.y } else { r.min.y } + out), vec2(r.width() * 0.62, 4.0))
    };
    p.rect_filled(g.expand(1.0), 3.0, if theme::light() { theme::frames().gamma_multiply(0.67) } else { Color32::from_black_alpha(170) });
    p.rect_filled(g, 2.0, c);
}

/// Loop grip under the pointer, if any.
fn edge(st: &Studio, p: Pos2, cell: CellRect, horizontal: bool) -> Option<(usize, usize, Grip)> {
    for (ci, c) in st.project.columns.iter().enumerate() {
        for (li, l) in c.loops.iter().enumerate() {
            let a = c.exposed(l.start);
            let n = l.virtual_len();
            let (ra, rb, rr) = (cell(ci, a), cell(ci, a + l.len() - 1), cell(ci, a + l.len() - 1 + n));
            let across = if horizontal { ra.y_range().contains(p.y) } else { ra.x_range().contains(p.x) };
            if !across { continue }
            let (s, e, r, v) = if horizontal { (ra.min.x, rb.max.x, rr.max.x, p.x) } else { (ra.min.y, rb.max.y, rr.max.y, p.y) };
            // Without repetitions both ends meet: inside is the source, outside the repetitions.
            if n > 0 && (v - r).abs() < GRIP_REACH || n == 0 && v > e && v - e < GRIP_REACH { return Some((ci, li, Grip::Repeat)) }
            if (v - e).abs() < GRIP_REACH { return Some((ci, li, Grip::End)) }
            if (v - s).abs() < GRIP_REACH { return Some((ci, li, Grip::Start)) }
        }
    }
    None
}

/// A drawing or a key of its own sits on this frame.
fn holds_something(st: &Studio, col: usize, f: usize) -> bool {
    st.project.columns.get(col).is_some_and(|c| c.raw(f).is_some() || st.project.object(c.obj).is_some_and(|o| o.has_key(f as f32)))
}
/// Middle-button pan speed against the pointer, before the preference.
pub const PAN: f32 = 1.4;
fn grid_input(ui: &mut Ui, st: &mut Studio, resp: &egui::Response, cell: CellRect, at: CellAt, horizontal: bool) {
    if let Some(p) = resp.hover_pos() {
        let h = st.sheet.sel.filter(|s| s.single() && s.col < st.project.columns.len()).map(|s| handle_hit(cell(s.col, s.b), horizontal));
        if h.is_some_and(|h| h.contains(p)) || edge(st, p, cell, horizontal).is_some() {
            ui.ctx().set_cursor_icon(if horizontal { egui::CursorIcon::ResizeHorizontal } else { egui::CursorIcon::ResizeVertical });
        }
    }
    // Middle button: drag the sheet around, in both directions.
    let middle = ui.input(|i| i.pointer.middle_down());
    if middle && st.sheet.zooming.is_none() && (st.sheet.panning == Some(horizontal) || st.sheet.panning.is_none() && resp.contains_pointer() && ui.input(|i| i.pointer.button_pressed(PointerButton::Middle))) {
        st.sheet.panning = Some(horizontal);
        // A little faster than the pointer, so a short movement goes a long way.
        let mut d = ui.input(|i| i.pointer.delta()) * PAN * st.prefs.timeline_pan;
        if st.sheet.pan_rows { d.x = 0.0 }
        // At once: animated steps cut each other short and the sheet lags behind the pointer.
        if d != egui::Vec2::ZERO { ui.scroll_with_delta_animation(d, egui::style::ScrollAnimation::none()) }
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        ui.ctx().request_repaint();
    }
    if !middle && st.sheet.panning == Some(horizontal) { (st.sheet.panning, st.sheet.pan_rows) = (None, false) }
    if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) { st.sheet.layer_focus = false }
    let press = ui.input(|i| i.pointer.press_origin());
    let (shift, alt) = ui.input(|i| (i.modifiers.shift, i.modifiers.alt));
    let now = ui.input(|i| i.time);
    let camera = |p: Pos2| horizontal && cell(CAMERA, 0).y_range().contains(p.y);
    let count = st.project.groups.len();
    let group_at = |p: Pos2| (GROUP..GROUP + count).find(|c| { let r = cell(*c, 0); if horizontal { r.y_range().contains(p.y) } else { r.x_range().contains(p.x) && p.y > ui.clip_rect().min.y + X_HEAD } });
    if resp.is_pointer_button_down_on() && st.sheet.drag.is_none() && ui.input(|i| i.pointer.primary_pressed()) {
        if let Some(p) = press {
            let (col, f) = at(p);
            // The keyboard follows the last editor used: the curve editor lets go of its keys.
            st.curves.sel.clear();
            st.sheet.drag = if let Some((col, obj, frame)) = hit_key(st, p, cell, f, horizontal) {
                let k = (obj, frame as i32);
                let was = st.sheet.keys.contains(&k);
                if shift { if !st.sheet.keys.remove(&k) { st.sheet.keys.insert(k); } }
                else if !was { st.sheet.keys = BTreeSet::from([k]); st.sheet.sel = None }
                st.stop();
                pick_row(st, col);
                Some(Drag::Hold { t0: now, at: p, col, frame, key: true, was })
            } else if let Some(s) = st.sheet.sel.filter(|s| !shift && s.single() && s.col < st.project.columns.len() && handle_hit(cell(s.col, s.b), horizontal).contains(p) && edge(st, p, cell, horizontal).is_none()) {
                Some(Drag::Expose { col: s.col, at: s.b })
            } else { match (edge(st, p, cell, horizontal), col) {
                (Some((col, lp, grip)), _) => Some(Drag::LoopEdge { col, lp, grip }),
                (None, Some(col)) if st.project.columns[col].clip.is_some() => {
                    let fps = st.project.fps;
                    let c = st.project.columns[col].clip.clone().filter(|c| c.holds(f, fps));
                    st.sheet.sel = None;
                    st.sheet.keys.clear();
                    st.select_column(col);
                    Some(c.map_or(Drag::Scrub, |c| Drag::Clip { col, grab: f, start: c.start }))
                }
                (None, Some(col)) => {
                    let inside = st.sheet.sel.filter(|s| s.has(col, f));
                    // Alt+drag slides one layer's cells; a selection over several layers is carried.
                    if let Some(s) = inside.filter(|s| alt && s.single()) { Some(Drag::Move { col, grab: f, len: s.b - s.a + 1 }) }
                    else if inside.is_some() && !shift { Some(Drag::Hold { t0: now, at: p, col, frame: f, key: false, was: true }) }
                    else if !shift && holds_something(st, col, f) {
                        // Selected at once; kept still, it is picked up like any selection.
                        st.sheet.sel = Some(Sel { col, to: col, a: f, b: f });
                        st.sheet.keys = st.project.columns.get(col).map(|c| c.obj).map_or(BTreeSet::new(), |o| keys_in(st, o, f, f));
                        st.select_column(col);
                        st.stop();
                        st.frame = f;
                        Some(Drag::Hold { t0: now, at: p, col, frame: f, key: false, was: false })
                    }
                    else {
                        // Shift extends the selection, to other layers too, from where it started.
                        match st.sheet.sel { Some(s) if shift && s.col < st.project.columns.len() => Some(Drag::Select { col: s.col, from: if f >= s.a { s.a } else { s.b } }), _ => Some(Drag::Select { col, from: f }) }
                    }
                }
                (None, None) if group_at(p).is_some() => { let col = group_at(p).unwrap_or(0); Some(Drag::Select { col, from: f }) }
                (None, None) if camera(p) => Some(Drag::Select { col: CAMERA, from: f }),
                (None, None) => Some(Drag::Scrub),
            } };
        }
    }
    let down = ui.input(|i| i.pointer.primary_down());
    if let (Some(Drag::Carry { .. }), true) = (st.sheet.drag, ui.input(|i| i.key_pressed(Key::Escape))) {
        put_back(st);
        st.sheet.snap = None;
        st.sheet.drag = None;
    }
    if !down {
        // A short press on a selection is a plain click.
        if let Some(Drag::Hold { col, frame, key, .. }) = st.sheet.drag {
            st.frame = frame;
            if !key {
                st.sheet.sel = Some(Sel { col, to: col, a: frame, b: frame });
                let obj = row_obj(st, col);
                st.sheet.keys = obj.map_or(BTreeSet::new(), |o| keys_in(st, o, frame, frame));
            }
        }
        // A click on a video only moves the playhead there.
        if let Some(Drag::Clip { col, grab, start }) = st.sheet.drag { if st.project.columns.get(col).and_then(|c| c.clip.as_ref()).is_some_and(|c| c.start == start) { st.stop(); st.frame = grab } }
        st.sheet.drag = None;
        st.sheet.snap = None;
    }
    if let (Some(d), Some(p)) = (st.sheet.drag.filter(|_| resp.is_pointer_button_down_on()), resp.interact_pointer_pos()) {
        let (under, f) = at(p);
        match d {
            Drag::Select { col, from } => {
                let (a, b) = (from.min(f), from.max(f));
                // Across layers too: from the layer it started on to the one under the pointer.
                let n = st.project.columns.len();
                let to = if col < n { under.filter(|c| *c < n).unwrap_or(col) } else { col };
                let s = Sel { col, to, a, b };
                st.sheet.sel = (col < GROUP).then_some(s);
                let objs: Vec<u32> = if col < n { s.cols().filter_map(|c| row_obj(st, c)).collect() } else { row_obj(st, col).into_iter().collect() };
                if !objs.is_empty() { st.sheet.keys = objs.into_iter().flat_map(|o| keys_in(st, o, a, b)).collect() }
                pick_row(st, col);
                st.stop();
                st.frame = f;
            }
            Drag::Hold { t0, at: from, col, frame, key, was } => {
                ui.ctx().request_repaint();
                let moved = p.distance(from) > DRAG_START;
                if (was || key) && moved {
                    // Already selected frames, and any key (selected on press), move at once:
                    // no waiting, only a few pixels of travel so that a click stays a click.
                    pick_up(st, !key);
                    st.sheet.drag = Some(Drag::Carry { grab: frame, from: (!key).then_some(col) });
                } else if moved {
                    // A drag that starts on a frame not yet selected selects a range, over
                    // several layers too.
                    st.sheet.drag = Some(Drag::Select { col, from: frame });
                } else if now - t0 >= LONG_PRESS {
                    // Held still: picked up, ready to move wherever the pointer goes.
                    pick_up(st, !key);
                    st.sheet.drag = Some(Drag::Carry { grab: frame, from: (!key).then_some(col) });
                }
            }
            Drag::Carry { grab, from } => {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                // Sideways by as many columns as the pointer has moved from where it pressed.
                let to = from.and_then(|c0| at(p).0.map(|t| t as i64 - c0 as i64));
                carry(st, f as i64 - grab as i64, to);
                // Near an edge, the timeline scrolls along.
                let (c, v) = (ui.clip_rect(), if horizontal { p.x } else { p.y });
                let (lo, hi) = if horizontal { (c.min.x, c.max.x) } else { (c.min.y + X_HEAD, c.max.y) };
                let d = if v > hi - 24.0 { -8.0 } else if v < lo + 24.0 { 8.0 } else { 0.0 };
                if d != 0.0 { ui.scroll_with_delta(if horizontal { vec2(d, 0.0) } else { vec2(0.0, d) }); ui.ctx().request_repaint() }
            }
            Drag::LoopEdge { col, lp, grip } => {
                ui.ctx().set_cursor_icon(if horizontal { egui::CursorIcon::ResizeHorizontal } else { egui::CursorIcon::ResizeVertical });
                if let Some(c) = st.project.columns.get_mut(col).filter(|c| lp < c.loops.len()) {
                    let l = c.loops[lp].clone();
                    let shift = c.exposed(l.start) - l.start;
                    let s = f.saturating_sub(shift);
                    match grip {
                        Grip::Start => { c.set_loop_range(lp, s.min(l.end), l.end); }
                        Grip::End => { c.set_loop_range(lp, l.start, s.max(l.start)); }
                        // Frame by frame: the last pass can stop anywhere.
                        Grip::Repeat => c.loops[lp].set_repeat(f.saturating_sub(l.end + shift)),
                    }
                }
            }
            Drag::Clip { col, grab, start } => if let Some(c) = st.project.columns.get_mut(col).and_then(|c| c.clip.as_mut()) {
                c.start = (start + f).saturating_sub(grab);
                if f != grab { ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing) }
            },
            Drag::Scrub => { st.stop(); st.frame = f; st.sheet.keys.clear() }
            Drag::Expose { col, at } => if f != at {
                let to = expose(st, col, at, f);
                st.sheet.drag = Some(Drag::Expose { col, at: to });
            },
            Drag::Move { col, grab, len } => if f != grab && move_cells(st, col, f as i64 - grab as i64, len) {
                st.sheet.drag = Some(Drag::Move { col, grab: f, len });
            },
        }
    }
    if matches!(st.sheet.drag, Some(Drag::Carry { .. })) {
        if let Some(p) = resp.interact_pointer_pos() {
            let t = format!("Moving {} key(s){}", st.sheet.keys.len(), if st.sheet.snap.as_ref().is_some_and(|s| s.cells.is_some()) { " and drawings" } else { "" });
            let g = ui.painter().layout_no_wrap(t, FontId::proportional(11.5), theme::on_accent());
            let r = Rect::from_min_size(p + vec2(14.0, -26.0), g.size() + vec2(14.0, 6.0));
            ui.painter().rect_filled(r, 8.0, theme::accent());
            ui.painter().galley(r.min + vec2(7.0, 3.0), g, theme::on_accent());
        }
    }
    if resp.hovered() && ui.input(|i| i.pointer.button_pressed(PointerButton::Secondary)) {
        if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
            let (col, f) = at(p);
            st.sheet.menu_frame = f;
            // Right-clicking outside the selection selects that cell first.
            if let Some(col) = col {
                if !st.sheet.sel.is_some_and(|s| s.has(col, f)) {
                    st.sheet.sel = Some(Sel { col, to: col, a: f, b: f });
                }
                st.select_column(col);
            }
        }
    }
    // A double click on a loop, its frames or their repetitions, opens its settings.
    if resp.double_clicked() && !shift {
        if let Some((Some(col), f)) = resp.interact_pointer_pos().map(at) {
            if let Some(lp) = st.project.columns.get(col).and_then(|c| c.loop_at(f)) { st.sheet.loop_open = Some((col, lp)) }
        }
    }
    resp.context_menu(|ui| cell_menu(ui, st));
}

fn cell_menu(ui: &mut Ui, st: &mut Studio) {
    let Some(s) = st.sheet.sel.filter(|s| s.col < st.project.columns.len()) else { ui.weak("No frames selected"); return };
    if st.project.columns[s.col].clip.is_some() { clip_menu(ui, st, s.col); return }
    let c = &st.project.columns[s.col];
    let hit = match c.slot(st.sheet.menu_frame) {
        Slot::Virtual { lp, .. } => Some(lp),
        Slot::Stored(i) => c.loops.iter().position(|l| (l.start..=l.end).contains(&i)),
    };
    let mut close = true;
    if let Some(lp) = hit {
        if icons::labeled(ui, &ic::SETTINGS, "Edit loop…").clicked() { st.sheet.loop_open = Some((s.col, lp)) }
        else if icons::labeled(ui, &ic::CHECKMARK, "Apply Loop").clicked() { st.project.apply_loop(s.col, lp); st.sheet.loop_open = None }
        else if icons::labeled(ui, &ic::PREVIEW_RANGE, "Set loop range to selection").clicked() {
            if let Some((_, a, b)) = stored(st) {
                if !st.project.columns[s.col].set_loop_range(lp, a, b) { st.status = "That range overlaps another loop".into() }
            }
        } else if icons::labeled(ui, &ic::X, "Remove Loop").clicked() { st.project.columns[s.col].loops.remove(lp); st.sheet.loop_open = None }
        else { close = false }
    } else if icons::labeled(ui, &ic::FILE_REFRESH, "Loop selected frames…").clicked() { repeat::run(st, "Loop the selected frames", make_loop) } else { close = false }
    ui.separator();
    let list: [Entry; 10] = [
        ("New drawing", &ic::FILE_NEW, new_drawing), ("Duplicate drawing", &ic::DUPLICATE, duplicate), ("Cut  (Ctrl X)", &ic::X, cut),
        ("Copy  (Ctrl C)", &ic::COPYDOWN, copy), ("Paste  (Ctrl V)", &ic::PASTEDOWN, paste), ("Repeat after  (Ctrl D)", &ic::DUPLICATE, repeat_frames), ("Insert blank frames", &ic::ADD, insert_blank),
        ("Delete frames", &ic::TRASH, delete), ("Clear (hold)", &ic::REMOVE, clear), ("Stop frame", &ic::PAUSE, stop_frame),
    ];
    for (n, i, f) in list { if icons::labeled(ui, i, n).clicked() { repeat::run(st, n, f); close = true } }
    icons::submenu(ui, &ic::MOD_LENGTH, "Exposure tools", |ui| cells_menu(ui, st));
    if close { ui.close_menu() }
}

fn column_menu(ui: &mut Ui, st: &mut Studio, col: usize) {
    let n = st.project.columns.len();
    let mut done = true;
    if st.project.columns[col].clip.is_some() { clip_menu(ui, st, col); ui.separator(); }
    else if icons::labeled(ui, &ic::IMAGE_DATA, "Aspect ratio…").clicked() { crate::dialogs::ask_layer_size(st, col); ui.close_menu(); return }
    if icons::labeled(ui, &ic::IMAGE_DATA, "Add raster level").clicked() { repeat::add_layer(st, LevelKind::Raster) }
    else if icons::labeled(ui, &ic::CURVE_DATA, "Add vector level").clicked() { repeat::add_layer(st, LevelKind::Vector) }
    else if icons::labeled(ui, &ic::TEXTURE_DATA, "Add Toonz raster level").clicked() { repeat::add_layer(st, LevelKind::Toonz) }
    else if icons::labeled(ui, &ic::FILE_FOLDER, "Group selected layers").clicked() { repeat::new_group(st, true) }
    else if st.project.columns[col].group.is_some() && icons::labeled(ui, &ic::LOOP_BACK, "Take out of the group").clicked() {
        let (o, g) = (selected_layers(st), st.project.columns[col].group);
        let (to, up) = g.map_or((0, None), |g| (st.project.top_of(g) + 1, st.project.group_of(g)));
        keep_active(st, |p| p.arrange(&o, to, up));
    }
    else if n > 1 && icons::labeled(ui, &ic::TRIA_UP, "Move up").clicked() { let o = st.project.columns[col].obj; nudge(st, o, true) }
    else if n > 1 && icons::labeled(ui, &ic::TRIA_DOWN, "Move down").clicked() { let o = st.project.columns[col].obj; nudge(st, o, false) }
    else if clip_items(ui, st) {}
    else if parent_menu(ui, st, &selected_layers(st)) {}
    else if icons::labeled(ui, &ic::FONT_DATA, "Rename").clicked() {
        let obj = st.project.columns[col].obj;
        st.sheet.rename = Some((obj, st.project.name_of(obj).to_string(), true));
    }
    else if icons::labeled(ui, &ic::TRASH, if selected_layers(st).len() > 1 { "Delete selected layers" } else { "Delete layer" }).clicked() {
        repeat::first(st, "Delete layers", |st| remove_selected_layers(st, col), delete_layers);
    } else { done = false }
    if done { ui.close_menu() }
}

/// "Parent to" for these objects: any layer or peg that would not make a loop, or none. True
/// when one was chosen.
pub fn parent_menu(ui: &mut Ui, st: &mut Studio, objs: &[u32]) -> bool {
    let p = &st.project;
    let options: Vec<(u32, String, ObjKind)> = p.objects.iter()
        .filter(|o| matches!(o.kind, ObjKind::Column | ObjKind::Peg) && objs.iter().all(|c| *c != o.id && p.can_parent(*c, o.id)))
        .map(|o| (o.id, o.name.clone(), o.kind)).collect();
    let linked = objs.iter().any(|o| p.object(*o).is_some_and(|o| o.parent.is_some()));
    // Several selected: the last one picked is the parent of the others.
    if objs.len() > 1 {
        let Some(last) = last_picked(st, objs) else { return false };
        let kids: Vec<u32> = objs.iter().copied().filter(|o| *o != last).collect();
        let fits = can_lead(p, last, &kids);
        let label = format!("Parent to \u{201c}{}\u{201d} (last selected)  (Ctrl P)", p.name_of(last));
        if fits && icons::labeled(ui, &ic::LINKED, &label).on_hover_text(format!("The {} other selected layers follow it", kids.len())).clicked() {
            parent_op(st, &kids, Some(last));
            return true;
        }
        if linked && icons::labeled(ui, &ic::UNLINKED, "Unparent the selection  (Alt P)").clicked() { parent_op(st, objs, None); return true }
        return false;
    }
    let mut chosen = None;
    icons::submenu(ui, &ic::LINKED, "Parent to", |ui| {
        if linked && icons::labeled(ui, &ic::UNLINKED, "No parent  (Alt P)").clicked() { chosen = Some(None) }
        if options.is_empty() { ui.weak("No other layer"); }
        for (id, name, kind) in options {
            if icons::labeled(ui, if kind == ObjKind::Peg { &ic::EMPTY_AXIS } else { &ic::RENDERLAYERS }, &name).clicked() { chosen = Some(Some(id)) }
        }
        if chosen.is_some() { ui.close_menu() }
    });
    let Some(to) = chosen else { return false };
    parent_op(st, objs, to);
    true
}
fn can_lead(p: &Project, id: u32, kids: &[u32]) -> bool {
    p.object(id).is_some_and(|o| matches!(o.kind, ObjKind::Column | ObjKind::Peg)) && kids.iter().all(|k| p.can_parent(*k, id))
}
/// Ctrl + P: the selected layers follow the one picked last.
pub fn parent_key(st: &mut Studio) {
    let objs = selected_objects(st);
    let Some(last) = last_picked(st, &objs).filter(|_| objs.len() > 1) else { st.status = "To parent: select the layers, then the parent last".into(); return };
    let kids: Vec<u32> = objs.into_iter().filter(|o| *o != last).collect();
    let name = st.project.name_of(last).to_string();
    if !can_lead(&st.project, last, &kids) {
        let kind = st.project.object(last).is_some_and(|o| matches!(o.kind, ObjKind::Column | ObjKind::Peg));
        st.status = if kind { "That link would create a loop".into() } else { format!("{name} cannot be a parent") };
        return;
    }
    parent_op(st, &kids, Some(last));
    st.status = format!("{} now follow{} {name}", if kids.len() > 1 { format!("{} layers", kids.len()) } else { st.project.name_of(kids[0]).to_string() }, if kids.len() > 1 { "" } else { "s" });
}
/// Alt + P: the selected layers follow nothing any more, and stay where they are.
pub fn unparent_key(st: &mut Studio) {
    let objs: Vec<u32> = selected_objects(st).into_iter().filter(|o| st.project.object(*o).is_some_and(|o| o.parent.is_some())).collect();
    if objs.is_empty() { st.status = "Nothing selected has a parent".into(); return }
    parent_op(st, &objs, None);
    st.status = format!("{} unparented", if objs.len() > 1 { format!("{} layers", objs.len()) } else { st.project.name_of(objs[0]).to_string() });
}
/// Again: the layers selected then follow the same parent, or none.
fn parent_op(st: &mut Studio, objs: &[u32], to: Option<u32>) {
    let name = to.map_or("Unparent".into(), |o| format!("Parent to {}", st.project.name_of(o)));
    repeat::first(st, &name, |st| parent_all(st, objs, to), move |st| {
        if to.is_some_and(|t| st.project.object(t).is_none()) { st.status = "The parent is gone".into(); return }
        let objs: Vec<u32> = selected_objects(st).into_iter().filter(|o| Some(*o) != to).collect();
        parent_all(st, &objs, to)
    })
}
/// Parent every object, each staying where it is now and following the parent from there on.
pub fn parent_all(st: &mut Studio, objs: &[u32], to: Option<u32>) {
    let (f, key) = (st.frame as f32, st.prefs.auto_key);
    let refused = objs.iter().filter(|o| !crate::rig::parent_keep(&mut st.project, **o, to, f, key)).count();
    if refused > 0 { st.status = "That link would create a loop".into() }
}
/// After the name of a layer that follows a parent: a small link and the parent's name, in the
/// colour of the name but faint. Without room for it, the link alone.
fn parent_note(ui: &Ui, st: &Studio, parent: u32, r: Rect, used: f32, color: Color32) {
    let faint = color.gamma_multiply(0.45);
    let x = r.min.x + used + 4.0;
    icons::paint(ui.painter(), pos2(x + 5.5, r.center().y), 11.0, &ic::LINKED, faint);
    let left = r.max.x - x - 14.0;
    let mut job = egui::text::LayoutJob::simple_singleline(st.project.name_of(parent).to_string(), FontId::proportional(11.0), faint);
    job.wrap = egui::text::TextWrapping::truncate_at_width(left.max(1.0));
    let g = ui.painter().layout_job(job);
    // A letter or two of a name says nothing.
    if left < 36.0 && g.rows.iter().any(|r| r.ends_with_newline || g.elided) { return }
    ui.painter().galley(pos2(x + 14.0, r.center().y - g.size().y / 2.0 + 0.5), g, faint);
}

/// Loop the selected frames: one loop on each selected layer, with linked settings.
pub fn make_loop(st: &mut Studio) {
    let Some(s) = st.sheet.sel else { st.status = "Select frames first".into(); return };
    let n = st.project.columns.len();
    let (mut made, mut taken, mut other) = (vec![], 0, 0);
    let (mut lo, mut hi) = (usize::MAX, 0);
    for col in s.cols().filter(|c| *c < n) {
        let c = &mut st.project.columns[col];
        if c.clip.is_some() || c.locked { other += 1; continue }
        // Virtual frames stand for their source.
        let (mut a, mut b) = (usize::MAX, 0);
        for f in s.a..=s.b { let i = c.slot(f).stored(); a = a.min(i); b = b.max(i); }
        match c.add_loop(a, b) {
            Some(i) => { let e = c.exposed(a); (lo, hi) = (lo.min(e), hi.max(e + b - a)); made.push((col, i)) }
            None => taken += 1,
        }
    }
    if made.is_empty() {
        st.status = if taken > 0 { "These frames already belong to a loop" } else if other > 0 { "Locked layers and videos cannot be looped" } else { "Select frames first" }.into();
        return;
    }
    st.sheet.sel = Some(Sel { col: s.col, to: s.to, a: lo, b: hi });
    st.sheet.loop_open = made.first().copied();
    st.sheet.loop_group = made;
    if taken > 0 { st.status = format!("{taken} layer{} skipped: those frames already belong to a loop", if taken > 1 { "s" } else { "" }) }
}
pub fn new_drawing(st: &mut Studio) { st.project.new_drawing(st.col, st.frame); }
pub fn duplicate(st: &mut Studio) {
    let Some(c) = st.project.columns.get_mut(st.col) else { return };
    let (Some(n), Some(l)) = (c.cell(st.frame), st.project.levels.get_mut(&c.level)) else { return };
    if let Some(k) = l.duplicate(n) { c.set(c.slot(st.frame).stored(), Some(k)) }
}
/// What Ctrl + C or Ctrl + X took last: Ctrl + V gives that back, and nothing else.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Held { #[default] Cells, Canvas, Curves, Modifiers, Layers }
/// Copied cells of one layer, with their drawings, so that they can go to another layer.
#[derive(Clone)]
struct Run { level: u32, cells: Vec<Option<u32>>, drawings: std::collections::BTreeMap<u32, Drawing> }
pub fn copy(st: &mut Studio) {
    let mut out = vec![];
    each_col(st, |st| out.push(copy_one(st)));
    // Clip layers have nothing to copy.
    let n = out.iter().flatten().map(|r| r.cells.len()).max().unwrap_or(0);
    if n == 0 { return }
    st.sheet.clip = out;
    st.sheet.held(Held::Cells);
    st.status = format!("{n} frame(s) copied");
}
fn copy_one(st: &Studio) -> Option<Run> {
    let (col, a, b) = stored(st)?;
    let c = &st.project.columns[col];
    let mut cells: Vec<_> = (a..=b).map(|i| c.cells.get(i).copied().flatten()).collect();
    // A selection starting on a held frame copies what is seen.
    if cells[0].is_none() { cells[0] = c.cell(c.exposed(a)) }
    let from = st.project.levels.get(&c.level);
    let drawings = cells.iter().flatten().filter_map(|n| Some((*n, from?.drawings.get(n)?.clone()))).collect();
    Some(Run { level: c.level, cells, drawings })
}
pub fn cut(st: &mut Studio) { copy(st); delete(st) }
/// Each copied layer goes into a layer of the selection, from its first one on. What was pasted
/// is selected.
pub fn paste(st: &mut Studio) {
    let Some(s) = st.sheet.sel else { return };
    let clip = st.sheet.clip.clone();
    let len = clip.iter().flatten().map(|r| r.cells.len()).max().unwrap_or(0);
    if len == 0 { return }
    let lo = *s.cols().start();
    let n = st.project.columns.len();
    let mut other = false;
    for (i, run) in clip.iter().enumerate().filter(|(i, _)| lo + i < n) {
        let Some(run) = run else { continue };
        st.sheet.sel = Some(Sel { col: lo + i, to: lo + i, ..s });
        other |= !paste_one(st, run);
    }
    let last = (lo + clip.len().max(1) - 1).min(n.saturating_sub(1)).max(lo);
    let a = s.a.min(s.b);
    st.sheet.sel = Some(if other { Sel { col: lo, to: last, ..s } } else { Sel { col: lo, to: last, a, b: a + len - 1 } });
    st.status = if other { "The copied frames come from another type of layer".into() } else { format!("{len} frame(s) pasted") };
}
/// False when the drawings are of a type this layer does not hold.
fn paste_one(st: &mut Studio, run: &Run) -> bool {
    let Some((col, a, _)) = stored(st) else { return true };
    let level = st.project.columns[col].level;
    let Some(l) = st.project.levels.get_mut(&level) else { return true };
    let fits = |d: &Drawing| matches!((d, l.kind), (Drawing::Raster(_), LevelKind::Raster) | (Drawing::Vector(_), LevelKind::Vector) | (Drawing::Toonz(_), LevelKind::Toonz));
    if !run.drawings.values().all(fits) { return false }
    // Within a layer the frames show the same drawings; another layer gets copies of its own.
    let mut map = std::collections::BTreeMap::new();
    let cells = run.cells.iter().map(|c| c.and_then(|n| {
        if n == STOP || level == run.level && l.drawings.contains_key(&n) { return Some(n) }
        if let Some(k) = map.get(&n) { return Some(*k) }
        let d = run.drawings.get(&n)?.duplicate();
        let k = l.next_number();
        l.drawings.insert(k, d);
        map.insert(n, k);
        Some(k)
    })).collect();
    st.project.columns[col].insert_cells(a, cells);
    true
}
/// Another scene is opened: what was copied stays, as drawings to add to its levels.
pub fn new_scene(st: &mut Studio) { for r in st.sheet.clip.iter_mut().flatten() { r.level = u32::MAX } st.sheet.layer_clip.leave() }
/// Ctrl + C, X, V, D and A work on the selected frames or, with none, on the one at the playhead.
fn at_playhead(st: &mut Studio) {
    if st.col < st.project.columns.len() { st.sheet.sel = Some(Sel { col: st.col, to: st.col, a: st.frame, b: st.frame }) }
}
pub fn copy_key(st: &mut Studio) { if st.sheet.sel.is_none() { at_playhead(st) } copy(st) }
pub fn cut_key(st: &mut Studio) { if st.sheet.sel.is_none() { at_playhead(st) } cut(st) }
/// Pasted at the playhead when it was moved away from the selection.
pub fn paste_key(st: &mut Studio) {
    if !st.sheet.sel.is_some_and(|s| s.has(st.col, st.frame)) { at_playhead(st) }
    paste(st)
}
/// The selected frames once more, right after them.
pub fn repeat_frames(st: &mut Studio) {
    if st.sheet.sel.is_none() { at_playhead(st) }
    let Some(s) = st.sheet.sel else { return };
    let (kept, held, said) = (st.sheet.clip.clone(), st.sheet.last, st.sheet.copied);
    st.sheet.clip.clear();
    copy(st);
    let next = s.a.max(s.b) + 1;
    st.sheet.sel = Some(Sel { a: next, b: next, ..s });
    paste(st);
    (st.sheet.clip, st.sheet.last, st.sheet.copied) = (kept, held, said);
    if let Some(s) = st.sheet.sel { st.frame = s.a }
}
/// Every frame of the active layer.
pub fn select_all(st: &mut Studio) {
    let Some(n) = st.project.columns.get(st.col).filter(|c| c.clip.is_none()).map(|c| c.len()).filter(|n| *n > 0) else { return };
    st.sheet.sel = Some(Sel { col: st.col, to: st.col, a: 0, b: n - 1 });
    st.sheet.keys = row_obj(st, st.col).map_or(BTreeSet::new(), |o| keys_in(st, o, 0, n - 1));
    st.sheet.layer_focus = false;
}
pub fn delete(st: &mut Studio) { each_col(st, |st| delete_one(st)) }
fn delete_one(st: &mut Studio) {
    let Some((col, a, b)) = stored(st) else { return };
    st.project.columns[col].remove_cells(a, b);
    st.sheet.loop_open = None;
}
fn insert_blank(st: &mut Studio) { each_col(st, |st| insert_blank_one(st)) }
fn insert_blank_one(st: &mut Studio) {
    let Some((col, a, b)) = stored(st) else { return };
    st.project.columns[col].insert_cells(a, vec![None; b - a + 1]);
}
pub fn clear(st: &mut Studio) { each_col(st, |st| clear_one(st)) }
fn clear_one(st: &mut Studio) {
    let Some((col, a, b)) = stored(st) else { return };
    for i in a..=b { st.project.columns[col].set(i, None) }
}
fn stop_frame(st: &mut Studio) { each_col(st, |st| stop_frame_one(st)) }
fn stop_frame_one(st: &mut Studio) {
    let Some((col, a, _)) = stored(st) else { return };
    st.project.columns[col].set(a, Some(STOP));
}

/// Visible drawings of the selection, one entry per stored cell.
fn visible(st: &Studio) -> Option<(usize, usize, usize, Vec<u32>)> {
    let (col, a, b) = stored(st)?;
    let c = &st.project.columns[col];
    Some((col, a, b, (a..=b).map(|i| c.cell(c.exposed(i)).unwrap_or(STOP)).collect()))
}
/// Back to cells, with repeats written as holds.
fn holds(v: &[u32]) -> Vec<Option<u32>> {
    (0..v.len()).map(|i| if i > 0 && v[i] == v[i - 1] { None } else { Some(v[i]) }).collect()
}
fn replace(st: &mut Studio, col: usize, a: usize, v: &[u32]) {
    for (i, c) in holds(v).into_iter().enumerate() { st.project.columns[col].set(a + i, c) }
}
pub fn reverse(st: &mut Studio) { each_col(st, |st| reverse_one(st)) }
fn reverse_one(st: &mut Studio) {
    let Some((col, a, _, mut v)) = visible(st) else { return };
    v.reverse();
    replace(st, col, a, &v);
}
fn swing(st: &mut Studio) { each_col(st, |st| swing_one(st)) }
fn swing_one(st: &mut Studio) {
    let Some((col, _, b, v)) = visible(st) else { return };
    if v.len() < 3 { return }
    let back: Vec<u32> = v[1..v.len() - 1].iter().rev().copied().collect();
    st.project.columns[col].insert_cells(b + 1, holds(&back));
}
/// Expose each distinct drawing of the selection for `n` frames.
pub fn step(st: &mut Studio, n: usize) { each_col(st, |st| step_one(st, n)) }
fn step_one(st: &mut Studio, n: usize) {
    let Some((col, a, b, v)) = visible(st) else { return };
    let mut d = v;
    d.dedup();
    let out: Vec<u32> = d.iter().flat_map(|x| std::iter::repeat(*x).take(n)).collect();
    let (old, new) = (b - a + 1, out.len());
    let c = &mut st.project.columns[col];
    if new > old { c.insert_cells(b + 1, vec![None; new - old]) }
    if new < old { c.remove_cells(a + new, b) }
    replace(st, col, a, &out);
    if let Some(s) = &mut st.sheet.sel { s.b = s.a + new - 1 }
}

/// Lengthen or shorten the hold that ends at exposed frame `at` so that it ends at `to`.
/// Later cells move along. Returns the frame it really ends at.
pub fn expose(st: &mut Studio, col: usize, at: usize, to: usize) -> usize {
    let c = &mut st.project.columns[col];
    if c.slot(at).is_virtual() { return at }
    let i = c.slot(at).stored();
    let end = if to > at {
        let last = c.cells.len() <= i + 1;
        c.insert_cells(i + 1, vec![None; to - at]);
        // Past the last drawing holds are implicit: a stop frame makes the length explicit.
        if last { c.set(i + to - at + 1, Some(STOP)) }
        to
    } else {
        let mut n = 0;
        while n < at - to && i > n && c.cells.get(i - n).copied().flatten().is_none() { n += 1 }
        if n > 0 { c.remove_cells(i + 1 - n, i) }
        at - n
    };
    if let Some(s) = &mut st.sheet.sel { s.b = end; s.a = s.a.min(end) }
    end
}
/// Slide the selected cells along their column; the cells they jump over close up behind them.
pub fn move_cells(st: &mut Studio, col: usize, by: i64, len: usize) -> bool {
    let Some((c, a, b)) = stored(st) else { return false };
    let to = a as i64 + by;
    if c != col || to < 0 || b + 1 - a != len { return false }
    if !st.project.columns[col].loops.is_empty() { st.status = "Apply or remove this layer's loops before moving cells".into(); return false }
    let c = &mut st.project.columns[col];
    let mut v: Vec<Option<u32>> = (a..=b).map(|i| c.cells.get(i).copied().flatten()).collect();
    if v[0].is_none() { v[0] = c.cell(a) }
    c.remove_cells(a, b);
    c.insert_cells(to as usize, v);
    st.sheet.sel = Some(Sel { col, to: col, a: to as usize, b: to as usize + len - 1 });
    true
}
fn restep(st: &mut Studio, d: i32) { each_col(st, |st| restep_one(st, d)) }
fn restep_one(st: &mut Studio, d: i32) {
    let Some((.., v)) = visible(st) else { return };
    let mut u = v.clone();
    u.dedup();
    let n = ((v.len() as f32 / u.len() as f32).round() as i32 + d).max(1);
    step(st, n as usize);
}
/// Keep one frame out of n.
fn each(st: &mut Studio, n: usize) { each_col(st, |st| each_one(st, n)) }
fn each_one(st: &mut Studio, n: usize) {
    let Some((col, a, b, v)) = visible(st) else { return };
    let out: Vec<u32> = v.iter().copied().step_by(n).collect();
    set_run(st, col, a, b, &out);
}
fn set_run(st: &mut Studio, col: usize, a: usize, b: usize, out: &[u32]) {
    let (old, new) = (b - a + 1, out.len());
    let c = &mut st.project.columns[col];
    if new > old { c.insert_cells(b + 1, vec![None; new - old]) }
    if new < old { c.remove_cells(a + new, b) }
    replace(st, col, a, out);
    if let Some(s) = &mut st.sheet.sel { s.b = s.a + new - 1 }
}
fn random(st: &mut Studio) { each_col(st, |st| random_one(st)) }
fn random_one(st: &mut Studio) {
    let Some((col, a, _, mut v)) = visible(st) else { return };
    let mut s = (new_uid() as u32).wrapping_mul(2654435761) | 1;
    for i in (1..v.len()).rev() {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        v.swap(i, s as usize % (i + 1));
    }
    replace(st, col, a, &v);
}
fn roll(st: &mut Studio, up: bool) { each_col(st, |st| roll_one(st, up)) }
fn roll_one(st: &mut Studio, up: bool) {
    let Some((col, a, _, mut v)) = visible(st) else { return };
    if up { v.rotate_left(1) } else { v.rotate_right(1) }
    replace(st, col, a, &v);
}
fn stretch(st: &mut Studio, num: usize, den: usize) { each_col(st, |st| stretch_one(st, num, den)) }
fn stretch_one(st: &mut Studio, num: usize, den: usize) {
    let Some((col, a, b, v)) = visible(st) else { return };
    let n = (v.len() * num / den).max(1);
    let out: Vec<u32> = (0..n).map(|i| v[i * v.len() / n]).collect();
    set_run(st, col, a, b, &out);
}
fn fill_empty(st: &mut Studio) { each_col(st, |st| fill_empty_one(st)) }
fn fill_empty_one(st: &mut Studio) {
    let Some(s) = st.sheet.sel else { return };
    for f in s.a..=s.b { if st.project.columns.get(s.col).is_some_and(|c| c.cell(f).is_none()) { st.project.new_drawing(s.col, f); } }
}
/// One frame per drawing of the level, starting at the selection or the playhead.
fn auto_expose(st: &mut Studio) {
    let col = st.col;
    let Some(c) = st.project.columns.get(col) else { return };
    let at = c.slot(st.sheet.sel.filter(|s| s.col == col).map_or(st.frame, |s| s.a)).stored();
    let list: Vec<u32> = st.project.levels[&c.level].drawings.keys().copied().collect();
    for (i, n) in list.into_iter().enumerate() { st.project.columns[col].set(at + i, Some(n)) }
}

pub fn loop_window(ctx: &egui::Context, st: &mut Studio) {
    let Some((col, lp)) = st.sheet.loop_open else { return };
    let mut open = true;
    let mut keep = true;
    crate::widgets::by_top(ctx, egui::Id::new("loop settings"), None);
    egui::Window::new("Loop").id(egui::Id::new("loop settings")).order(egui::Order::Foreground).open(&mut open).resizable(false).collapsible(false).default_pos([700.0, 300.0])
        .show(ctx, |ui| {
            let group = if st.sheet.loop_group.first() == Some(&(col, lp)) { st.sheet.loop_group.clone() } else { vec![(col, lp)] };
            keep = loop_tool::settings_ui(ui, &mut st.project, &group)
        });
    if !open || !keep { st.sheet.loop_open = None }
}

/// Fill of selected cells: the accent at a low alpha.
fn sel_fill() -> Color32 { theme::wash(38) }

#[cfg(test)]
impl Sheet { pub fn panning_now(&self) -> Option<bool> { self.panning } pub fn reach(&self) -> usize { self.reach } }
#[cfg(test)]
mod tests {
    use super::*;
    fn studio() -> Studio {
        let mut st = Studio::new();
        st.project.width = 4;
        st.project.height = 4;
        for f in 0..3 { st.project.new_drawing(0, f); }
        st.sheet.sel = Some(Sel { col: 0, to: 0, a: 0, b: 2 });
        st
    }
    fn seq(st: &Studio) -> Vec<u32> { (0..st.project.columns[0].len()).map(|f| st.project.columns[0].cell(f).unwrap_or(0)).collect() }
    #[test]
    fn steps_reverse_swing_paste() {
        let mut st = studio();
        step(&mut st, 2);
        assert_eq!(st.project.columns[0].cells, [Some(1), None, Some(2), None, Some(3)]);
        assert_eq!(st.project.columns[0].cell(5), Some(3));
        step(&mut st, 1);
        assert_eq!(seq(&st), [1, 2, 3]);
        reverse(&mut st);
        assert_eq!(seq(&st), [3, 2, 1]);
        swing(&mut st);
        assert_eq!(seq(&st), [3, 2, 1, 2]);
        copy(&mut st);
        paste(&mut st);
        assert_eq!(seq(&st), [3, 2, 1, 3, 2, 1, 2]);
        delete(&mut st);
        assert_eq!(seq(&st), [3, 2, 1, 2]);
    }
    #[test]
    fn frames_go_to_another_layer_with_their_drawings() {
        let mut st = studio();
        st.add_layer(LevelKind::Raster);
        let new = st.col;
        let old = 1 - new;
        let at = |col, a, b| Some(Sel { col, to: col, a, b });
        st.sheet.sel = at(old, 0, 2);
        copy_key(&mut st);
        // The playhead moved to the other layer: pasted there, as drawings of its own.
        (st.col, st.frame) = (new, 4);
        paste_key(&mut st);
        let c = &st.project.columns[new];
        let ids: Vec<_> = (4..7).filter_map(|f| c.cell(f)).collect();
        assert_eq!(ids.len(), 3);
        assert!(ids.iter().all(|n| st.project.levels[&c.level].drawings.contains_key(n)) && ids[0] != ids[1]);
        assert_eq!(st.sheet.sel, at(new, 4, 6), "what was pasted is selected");
        // A Vector layer does not hold pixels.
        st.add_layer(LevelKind::Vector);
        st.frame = 0;
        let before = st.project.columns[st.col].cells.clone();
        paste_key(&mut st);
        assert_eq!(st.project.columns[st.col].cells, before);
        assert!(st.status.contains("another type"));
    }
    #[test]
    fn frames_repeat_and_are_all_selected() {
        let mut st = studio();
        select_all(&mut st);
        assert_eq!(st.sheet.sel, Some(Sel { col: 0, to: 0, a: 0, b: 2 }));
        repeat_frames(&mut st);
        assert_eq!(seq(&st), [1, 2, 3, 1, 2, 3]);
        assert_eq!(st.sheet.sel, Some(Sel { col: 0, to: 0, a: 3, b: 5 }));
        // Without a selection: the frame at the playhead.
        (st.sheet.sel, st.frame) = (None, 1);
        cut_key(&mut st);
        assert_eq!(seq(&st), [1, 3, 1, 2, 3]);
        st.frame = 0;
        paste_key(&mut st);
        assert_eq!(seq(&st), [2, 1, 3, 1, 2, 3]);
    }
    #[test]
    fn exposure_handle_and_moves() {
        let mut st = studio();
        st.sheet.sel = Some(Sel { col: 0, to: 0, a: 0, b: 0 });
        assert_eq!(expose(&mut st, 0, 0, 2), 2);
        assert_eq!(seq(&st), [1, 1, 1, 2, 3]);
        assert_eq!(expose(&mut st, 0, 2, 1), 1);
        assert_eq!(seq(&st), [1, 1, 2, 3]);
        assert_eq!(expose(&mut st, 0, 1, 0), 0);
        assert_eq!(expose(&mut st, 0, 0, 0), 0);
        assert_eq!(seq(&st), [1, 2, 3]);
        assert!(move_cells(&mut st, 0, 2, 1));
        assert_eq!(seq(&st), [2, 3, 1]);
        assert_eq!(expose(&mut st, 0, 2, 4), 4);
        assert_eq!((st.project.columns[0].cell(4), st.project.columns[0].cell(5)), (Some(1), None));
    }
    #[test]
    fn cell_commands() {
        let mut st = studio();
        restep(&mut st, 1);
        assert_eq!(seq(&st), [1, 1, 2, 2, 3]);
        restep(&mut st, -1);
        assert_eq!(seq(&st), [1, 2, 3]);
        roll(&mut st, true);
        assert_eq!(seq(&st), [2, 3, 1]);
        stretch(&mut st, 2, 1);
        assert_eq!(seq(&st), [2, 2, 3, 3, 1]);
        each(&mut st, 2);
        assert_eq!(seq(&st), [2, 3, 1]);
        random(&mut st);
        let mut v: Vec<u32> = (0..3).map(|f| st.project.columns[0].cell(f).unwrap()).collect();
        v.sort();
        assert_eq!(v, [1, 2, 3]);
    }
    #[test]
    fn the_play_range_is_set_from_the_frame_numbers() {
        let mut st = studio();
        for f in 3..20 { st.project.new_drawing(0, f); }
        set_start(&mut st, 4);
        assert_eq!(st.project.play_range(), (4, 19));
        set_end(&mut st, 9);
        assert_eq!(st.project.play_range(), (4, 9));
        // The other end gives way rather than leaving a range of one frame.
        set_start(&mut st, 12);
        assert_eq!(st.project.play_range(), (12, 19));
        set_end(&mut st, 6);
        assert_eq!(st.project.play_range(), (0, 6));
    }
    #[test]
    fn loop_from_selection_opens_settings() {
        let mut st = studio();
        st.sheet.sel = Some(Sel { col: 0, to: 0, a: 1, b: 2 });
        make_loop(&mut st);
        assert_eq!(st.sheet.loop_open, Some((0, 0)));
        assert_eq!(seq(&st), [1, 2, 3, 2, 3, 2, 3]);
    }
    #[test]
    fn a_loop_is_found_from_its_frames_and_their_repetitions() {
        let mut st = studio();
        st.sheet.sel = Some(Sel { col: 0, to: 0, a: 1, b: 2 });
        make_loop(&mut st);
        let c = &st.project.columns[0];
        let end = 2 + c.loops[0].virtual_len();
        for f in 0..end + 3 { assert_eq!(c.loop_at(f), (1..=end).contains(&f).then_some(0), "{f}") }
    }
    #[test]
    fn a_loop_on_several_layers_makes_one_per_layer_with_linked_settings() {
        let mut st = Studio::new();
        (st.project.width, st.project.height) = (8, 8);
        for _ in 0..2 { st.add_layer(LevelKind::Raster) }
        for c in 0..3 { for f in 0..3 { st.project.new_drawing(c, f); } }
        st.project.columns[2].add_loop(1, 1);
        st.sheet.sel = Some(Sel { col: 0, to: 2, a: 1, b: 2 });
        make_loop(&mut st);
        assert_eq!(st.sheet.loop_group, [(0, 0), (1, 0)]);
        assert_eq!(st.sheet.loop_open, Some((0, 0)));
        assert!(st.status.contains("1 layer skipped"), "{}", st.status);
        assert_eq!(st.project.columns[2].loops.len(), 1);
        // The settings change every loop made together, then each can be changed alone.
        let g = st.sheet.loop_group.clone();
        loop_tool::share(&mut st.project, &g, None, Some(4), Some(true));
        for c in 0..2 { let l = &st.project.columns[c].loops[0]; assert_eq!((l.virtual_len(), l.ping_pong), (4, true)) }
        loop_tool::share(&mut st.project, &g[1..], Some(2), None, None);
        assert_eq!((st.project.columns[0].loops[0].virtual_len(), st.project.columns[1].loops[0].virtual_len()), (4, 2));
        // Another loop opened alone is not linked.
        st.sheet.loop_open = Some((2, 0));
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |ctx| loop_window(ctx, &mut st));
        assert_eq!(st.sheet.loop_open, Some((2, 0)));
    }
    #[test]
    fn the_stage_panel_picks_several_and_the_last_one_is_the_parent() {
        let mut st = Studio::new();
        for _ in 0..3 { st.add_layer(LevelKind::Raster) }
        let peg = st.project.add_object("Peg1".into(), ObjKind::Peg);
        let l: Vec<u32> = st.project.columns.iter().map(|c| c.obj).collect();
        let order = crate::panels::rows(&st.project);
        pick_object(&mut st, l[3], false, false, &order);
        pick_object(&mut st, l[0], true, false, &order);
        pick_object(&mut st, peg, true, false, &order);
        pick_object(&mut st, l[1], true, false, &order);
        let sel = selected_objects(&st);
        assert_eq!(sel.len(), 4, "{sel:?}");
        assert_eq!(last_picked(&st, &sel), Some(l[1]));
        // Taken out again: the one picked before is the last.
        pick_object(&mut st, l[1], true, false, &order);
        let sel = selected_objects(&st);
        assert_eq!((sel.len(), last_picked(&st, &sel), st.obj), (3, Some(peg), peg));
        // The timeline's layers are the layers of that selection.
        assert_eq!(selected_layers(&st).len(), 1);
        // Shift: everything between, in the rows' order.
        pick_object(&mut st, l[0], false, false, &order);
        pick_object(&mut st, l[2], false, true, &order);
        assert_eq!(selected_objects(&st).len(), 3);
        assert_eq!(last_picked(&st, &selected_objects(&st)), Some(l[2]));
        // Parented to the last one picked.
        let sel = selected_objects(&st);
        let kids: Vec<u32> = sel.iter().copied().filter(|o| *o != l[2]).collect();
        let to = last_picked(&st, &sel);
        parent_all(&mut st, &kids, to);
        assert!(kids.iter().all(|k| st.project.object(*k).unwrap().parent == Some(l[2])));
        // A plain click picks one alone.
        pick_object(&mut st, peg, false, false, &order);
        assert_eq!(selected_objects(&st), [peg]);
    }
    #[test]
    fn every_kind_of_layer_has_an_opacity_slider_on_its_header() {
        let mut st = Studio::new();
        st.add_layer(LevelKind::Toonz);
        st.add_layer(LevelKind::Vector);
        let ctx = egui::Context::default();
        let mut t = 0.0;
        let mut run = |st: &mut Studio, obj: u32, events: Vec<egui::Event>| {
            t += 0.1;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), time: Some(t), events, ..Default::default() };
            let _ = ctx.run(input, |ctx| { egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| opacity_pill(ui, st, obj, 100.0)); });
        };
        let button = |x: f32, pressed| egui::Event::PointerButton { pos: pos2(x, 9.0), button: PointerButton::Primary, pressed, modifiers: Default::default() };
        let objs: Vec<u32> = st.project.columns.iter().map(|c| c.obj).collect();
        st.prefs.auto_key = false;
        // The first frame only measures the area.
        run(&mut st, objs[0], vec![]);
        for (i, o) in objs.iter().enumerate() {
            let x = 3.0 + 94.0 * 0.4;
            run(&mut st, *o, vec![egui::Event::PointerMoved(pos2(x, 9.0))]);
            // Apart enough not to count as a double-click.
            for _ in 0..6 { run(&mut st, *o, vec![]) }
            run(&mut st, *o, vec![button(x, true)]);
            run(&mut st, *o, vec![button(x, false)]);
            let v = st.project.object(*o).unwrap().channels[OPACITY].eval(0.0);
            assert!((v - 40.0).abs() <= 1.0, "layer {i}: {v}");
            assert!(st.project.opacity(*o, 0.0) < 0.5);
        }
        // Double-click: fully opaque again.
        let o = objs[0];
        for _ in 0..6 { run(&mut st, o, vec![]) }
        for _ in 0..2 { run(&mut st, o, vec![button(50.0, true)]); run(&mut st, o, vec![button(50.0, false)]); }
        assert_eq!(st.project.object(o).unwrap().channels[OPACITY].eval(0.0), 100.0);
        // With auto key, a change at another frame is a key there.
        st.prefs.auto_key = true;
        st.frame = 10;
        run(&mut st, o, vec![egui::Event::PointerMoved(pos2(20.0, 9.0))]);
        run(&mut st, o, vec![button(20.0, true)]);
        run(&mut st, o, vec![button(20.0, false)]);
        assert!(st.project.object(o).unwrap().channels[OPACITY].key_at(10.0).is_some());
    }
    #[test]
    fn a_selection_over_several_layers_moves_together() {
        let mut st = Studio::new();
        (st.project.width, st.project.height) = (8, 8);
        for _ in 0..2 { st.add_layer(LevelKind::Raster) }
        for c in 0..3 { for f in 0..3 { st.project.new_drawing(c, f); } }
        let row = |st: &Studio, c: usize| (0..6).map(|f| st.project.columns[c].cells.get(f).copied().flatten()).collect::<Vec<_>>();
        let before: Vec<_> = (0..3).map(|c| row(&st, c)).collect();
        st.sheet.sel = Some(Sel { col: 0, to: 1, a: 0, b: 2 });
        pick_up(&mut st, true);
        carry(&mut st, 3, None);
        for c in 0..2 { assert_eq!(row(&st, c)[3..6], before[c][0..3], "layer {c} moved three frames on"); assert!(row(&st, c)[0..3].iter().all(|x| x.is_none())) }
        assert_eq!(row(&st, 2), before[2], "the layer outside the selection stays");
        assert_eq!(st.sheet.sel, Some(Sel { col: 0, to: 1, a: 3, b: 5 }));
        // Sideways too, when every layer lands on one of its kind.
        carry(&mut st, 0, Some(1));
        assert_eq!(st.sheet.sel.map(|s| (s.col, s.to)), Some((1, 2)));
        assert!(row(&st, 2)[0..3].iter().all(|x| x.is_some()) && row(&st, 0)[0..3].iter().all(|x| x.is_none()));
    }
}

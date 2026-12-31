//! Tool inventory (from toolcommandids.h) and the options each tool exposes.
use crate::app::Studio;
use crate::brush_engine::Blend;
use crate::icon_data as ic;
use crate::icons::{self, Icon};
use crate::{theme, widgets};
use crate::model::LevelKind;
use crate::raster_tools::Target;
use crate::vector_tools::TapeMode;
use eframe::egui::{self, DragValue, Ui};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, serde::Serialize, serde::Deserialize)]
pub enum Tool {
    Animate, Select, Brush, Geometric, Type, Fill, PaintBrush, Eraser, Tape, Finger,
    /// Picks from the active layer or from the image (`Opts::pick_image`), a tool of its own before 0.2.47.
    #[serde(alias = "RgbPicker")]
    StylePicker,
    ControlPoint,
    Pinch, Pump, Magnet, Bender, Iron, Cutter, Skeleton, Hook, Tracker, Ruler, Hand, Rotate, Zoom, OutOfPeg,
}
use Tool::*;
pub const TOOLS: [Tool; 26] = [
    Animate, Select, Brush, Geometric, Type, Fill, PaintBrush, Eraser, Tape, Finger, StylePicker, ControlPoint,
    Pinch, Pump, Magnet, Bender, Iron, Cutter, Skeleton, Hook, Tracker, Ruler, Hand, Rotate, Zoom, OutOfPeg,
];
pub const GROUPS: [(&str, &[Tool]); 5] = [
    ("Pose & Select", &[Select, Animate, Skeleton, Hook, Tracker]),
    ("Draw", &[Brush, PaintBrush, Geometric, Type, Eraser, Finger, OutOfPeg]),
    ("Fill & Color", &[Fill, Tape, StylePicker]),
    ("Shape Lines", &[ControlPoint, Pinch, Pump, Magnet, Bender, Iron, Cutter]),
    ("View", &[Hand, Zoom, Rotate, Ruler]),
];
impl Tool {
    /// Short name for the tool grid.
    pub fn label(self) -> &'static str {
        match self {
            PaintBrush => "Paint", Geometric => "Shapes", StylePicker => "Picker", ControlPoint => "Points",
            Type => "Text", Finger => "Smudge", Animate => "Animate", Select => "Select", Skeleton => "Skeleton", OutOfPeg => "Off pegs", t => t.name(),
        }
    }
    pub fn info(self) -> (&'static Icon, &'static str) {
        match self {
            Animate => (&ic::TOOL_ANIMATE, "Animate  (A)\nMove, rotate and scale the selected object\nG move, R rotate, S scale; X or Y to constrain\nThen a number for an exact value: S Y 0.5"),
            Select => (&ic::TOOL_SELECTION, "Selection  (S)\nRectangle, freehand or polyline\nDrag the round mark, or Alt + click, to place the anchor point"),
            Brush => (&ic::TOOL_BRUSH, "Brush  (B)"),
            Geometric => (&ic::TOOL_GEOMETRIC, "Geometric  (G)"),
            Type => (&ic::TOOL_TYPE, "Text  (Y)\nOn a raster, Toonz Raster or vector layer"),
            Fill => (&ic::TOOL_FILL, "Fill  (F)"),
            PaintBrush => (&ic::TOOL_PAINTBRUSH, "Paint Brush  (P)\nPaint areas without covering lines"),
            Eraser => (&ic::TOOL_ERASER, "Eraser  (E)"),
            Tape => (&ic::TOOL_TAPE, "Tape  (Shift T)\nClose gaps in lines"),
            Finger => (&ic::TOOL_FINGER, "Finger\nSmudge"),
            StylePicker => (&ic::TOOL_STYLEPICKER, "Color Picker  (K or R)\nK picks from the active layer, R from the final image"),
            ControlPoint => (&ic::TOOL_CONTROLPOINTEDITOR, "Control Point Editor  (C)"),
            Pinch => (&ic::TOOL_PINCH, "Pinch  (M)\nPull a line"),
            Pump => (&ic::TOOL_PUMP, "Pump\nDrag up or down to change thickness"),
            Magnet => (&ic::TOOL_MAGNET, "Magnet\nDeform lines around the cursor"),
            Bender => (&ic::TOOL_BENDER, "Bender\nDraw a hinge across lines, then drag to bend"),
            Iron => (&ic::TOOL_IRON, "Iron\nSmooth lines"),
            Cutter => (&ic::TOOL_CUTTER, "Cutter\nSplit lines"),
            Skeleton => (&ic::TOOL_SKELETON, "Skeleton  (V)\nBuild, pose, inverse kinematics"),
            Hook => (&ic::TOOL_HOOK, "Hook  (O)\nReference points that children follow"),
            Tracker => (&ic::TOOL_TRACKER, "Tracker\nTrack a feature over frames into a hook"),
            Ruler => (&ic::TOOL_RULER, "Ruler"),
            OutOfPeg => (&ic::TOOL_OUT_OF_PEG, "Out of peg  (Shift P)\nMove, turn and scale the drawings of the onion skin, to draw between them\nDouble click a drawing to put it back"),
            Hand => (&ic::TOOL_HAND, "Hand  (H, Space, middle drag)"),
            Rotate => (&ic::TOOL_ROTATE, "Rotate view"),
            Zoom => (&ic::TOOL_ZOOM, "Zoom  (Z, wheel)"),
        }
    }
    pub fn name(self) -> &'static str { match self { OutOfPeg => return "Out of peg", StylePicker => return "Color Picker", _ => {} } self.info().1.split(['\n', ' ']).next().unwrap_or("") }
    pub fn works_on(self, k: Option<LevelKind>) -> bool {
        match self {
            ControlPoint | Pinch | Pump | Magnet | Bender | Iron | Cutter => k == Some(LevelKind::Vector),
            PaintBrush | Finger | Tracker => matches!(k, Some(LevelKind::Raster | LevelKind::Toonz)),
            Select | Brush | Geometric | Type | Fill | Eraser | Tape | Hook => k.is_some(),
            _ => true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Region { Normal, Rect, Freehand, Polyline }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shape { Rectangle, Circle, Ellipse, Line, Polyline, Arc, Polygon }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SkelMode { Build, Animate, Ik }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum AnimMode { All, Move, Rotate, Scale, Shear, Center }

pub struct Opts {
    pub anim: AnimMode,
    pub lock_x: bool,
    pub lock_y: bool,
    pub global_key: bool,
    /// The two scales of the options bar change together.
    pub link_scale: bool,
    pub auto_select: bool,
    pub select: Region,
    pub keep_width: bool,
    /// Selection: the width and the height change together.
    pub keep_shape: bool,
    pub include_touching: bool,
    pub size: f32,
    pub hardness: f32,
    pub accuracy: f32,
    pub smooth: f32,
    pub pressure: bool,
    pub under: bool,
    pub auto_close: bool,
    pub auto_fill: bool,
    pub auto_group: bool,
    pub lock_alpha: bool,
    pub behind: bool,
    pub shape: Shape,
    pub sides: u32,
    pub look: crate::text_tool::Look,
    pub fill: Region,
    pub fill_target: Target,
    pub gap: u32,
    pub tolerance: u8,
    pub fill_selective: bool,
    /// Bucket: the lines of every visible layer bound the fill, not only the active layer's.
    pub fill_all: bool,
    pub erase: Region,
    pub erase_target: Target,
    pub erase_selective: bool,
    pub invert: bool,
    pub frame_range: bool,
    pub paint_target: Target,
    /// Color Picker: the final image, not only the active layer.
    pub pick_image: bool,
    pub tape: TapeMode,
    pub tape_rect: bool,
    pub tape_join: bool,
    pub tape_smooth: bool,
    pub tape_dist: f32,
    pub tape_angle: f32,
    pub finger: f32,
    pub pinch: f32,
    pub corner: f32,
    pub pump: f32,
    pub magnet: f32,
    pub iron: f32,
    pub cut_snap: bool,
    pub skel: SkelMode,
    pub track: f32,
}
impl Default for Opts {
    fn default() -> Self {
        Opts {
            anim: AnimMode::All, lock_x: false, lock_y: false, global_key: false, link_scale: false, auto_select: false, select: Region::Freehand,
            keep_width: false, keep_shape: false, include_touching: true, size: 8.0, hardness: 1.0, accuracy: 60.0, smooth: 2.0, pressure: true,
            under: false, auto_close: false, auto_fill: false, auto_group: false, lock_alpha: false, behind: false,
            shape: Shape::Rectangle, sides: 5, look: Default::default(), fill: Region::Normal,
            fill_target: Target::Areas, gap: 0, tolerance: 60, fill_selective: false, fill_all: false, erase: Region::Normal,
            erase_target: Target::Both, erase_selective: false, invert: false, frame_range: false, paint_target: Target::Areas, pick_image: false,
            tape: TapeMode::EndToEnd, tape_rect: false, tape_join: true, tape_smooth: false, tape_dist: 20.0, tape_angle: 60.0,
            finger: 30.0, pinch: 120.0, corner: 60.0, pump: 60.0, magnet: 80.0, iron: 40.0, cut_snap: false,
            skel: SkelMode::Build, track: 31.0,
        }
    }
}

/// Full slider in a panel, compact field in the options bar.
fn num(ui: &mut Ui, label: &str, v: &mut f32, a: f32, b: f32) {
    if !ui.layout().is_horizontal() {
        if a > 0.0 && b / a > 50.0 { widgets::slider_log(ui, label, v, a..=b) } else { widgets::slider(ui, label, v, a..=b) };
        return;
    }
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(egui::RichText::new(label).color(theme::dim()));
        ui.add_sized([44.0, 24.0], DragValue::new(v).range(a..=b).speed(((b - a) / 400.0).clamp(0.02, 2.0)).max_decimals(2));
    });
}
/// How far a size moves for each point the pointer is dragged. `base` holds up to 15 px, where a
/// pixel more or less shows; past that each point counts for more, up to `most`.
pub fn size_speed(v: f32, base: f32, most: f32) -> f32 { (base * (1.0 + 0.2 * (v - 15.0).max(0.0))).min(most) }
/// A marked size lets go after this many points of pointer travel, and never sooner than this many
/// seconds: a quick drag feels it as much as a slow one.
const MARK_HOLD: f32 = 30.0;
const MARK_TIME: f32 = 0.25;
/// A size being dragged.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SizeDrag {
    v: f32,
    /// On a mark: how far the pointer pushed since, one way or the other.
    held: Option<f32>,
    /// What was last given out.
    shown: f32,
}
impl SizeDrag {
    pub fn new(v: f32) -> Self { SizeDrag { v, held: None, shown: v } }
    /// The size really in use, when a limit kept it from the one given: turning back then answers at once.
    pub fn sync(&mut self, real: f32) { if real != self.shown { *self = Self::new(real) } }
    /// The pointer moved by `dx` points in `dt` seconds. Each point moves the size by `speed`, and
    /// a mark met on the way holds it. No size is skipped.
    pub fn step(&mut self, dx: f32, dt: f32, speed: impl Fn(f32) -> f32, marks: &[f32]) -> f32 {
        if dx == 0.0 { return self.shown }
        let mut left = dx.clamp(-10_000.0, 10_000.0);
        // On a mark, a quick push counts no more than one that lasts `MARK_TIME`.
        let most = MARK_HOLD / MARK_TIME * dt.clamp(0.0, 0.1);
        while left != 0.0 {
            if let Some(h) = &mut self.held {
                *h += left.clamp(-most, most);
                if h.abs() <= MARK_HOLD { break }
                // Out, by what is past the hold.
                left = (h.abs() - MARK_HOLD) * h.signum();
                self.held = None;
            }
            let (dir, k) = (left.signum(), speed(self.v).max(1e-4));
            if dir < 0.0 && self.v <= 0.1 { break }
            let part = left.abs().min(1.0);
            let next = marks.iter().copied().filter(|m| (m - self.v) * dir > 0.0 && (m - self.v) * dir <= k * part).min_by(|a, b| (a - self.v).abs().total_cmp(&(b - self.v).abs()));
            if let Some(m) = next {
                left -= (m - self.v).abs() / k * dir;
                (self.v, self.held) = (m, Some(0.0));
                if left * dir <= 0.0 { break }
            } else {
                self.v += k * part * dir;
                left -= part * dir;
            }
        }
        self.shown = if self.held.is_some() { self.v } else if self.v < 30.0 { (self.v * 10.0).round() / 10.0 } else { self.v.round() };
        self.shown
    }
}
fn same_size(a: f32, b: f32) -> bool { (a - b).abs() < 0.005 }
/// The brush size: a gentle drag for the small ones. A right click marks the size shown, which
/// drags then stop at; a right click on a marked size takes the mark away.
fn size_field(ui: &mut Ui, v: &mut f32, a: f32, b: f32, marks: &mut Vec<f32>) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(egui::RichText::new("Size").color(theme::dim()));
        let old = *v;
        let most = (b - a) / 240.0;
        let resp = ui.add_sized([44.0, 24.0], DragValue::new(v).range(a..=b).speed(size_speed(old, 0.1, most)).max_decimals(2));
        let (right, pressed, shift, dt) = ui.input(|i| (i.pointer.secondary_down(), i.pointer.secondary_pressed(), i.modifiers.shift, i.unstable_dt));
        if right && resp.is_pointer_button_down_on() { *v = old }
        else if resp.dragged() {
            let id = resp.id.with("size drag");
            let mut drag = if resp.drag_started() { SizeDrag::new(old) } else { ui.data(|d| d.get_temp::<SizeDrag>(id)).unwrap_or(SizeDrag::new(old)) };
            drag.sync(old);
            let d = resp.drag_delta();
            *v = drag.step((d.x - d.y) * if shift { 0.1 } else { 1.0 }, dt, |v| size_speed(v, 0.1, most), marks).clamp(a, b);
            ui.data_mut(|d| d.insert_temp(id, drag));
        }
        // At the press: a pen often slides before its button is let go.
        if pressed && resp.contains_pointer() {
            let n = marks.len();
            marks.retain(|m| !same_size(*m, *v));
            if marks.len() == n { marks.push((*v * 100.0).round() / 100.0); marks.sort_by(f32::total_cmp) }
        }
        let on = marks.iter().any(|m| same_size(*m, *v));
        if on { ui.painter().rect_filled(egui::Rect::from_center_size(resp.rect.center_bottom() - egui::vec2(0.0, 3.0), egui::vec2(16.0, 2.0)), 1.0, theme::accent_hot()); }
        let mut tip = String::from(if on { "Right-click: this size no longer snaps" } else { "Right-click: snap to this size" });
        if !marks.is_empty() { tip += &format!("\nSnaps to {} px", marks.iter().map(|m| m.to_string()).collect::<Vec<_>>().join(", ")) }
        resp.on_hover_text(tip);
    });
}
/// Mirror, exact place, size and angle of what is selected in the drawing, about its anchor point.
/// The numbers go behind a button when the bar has no room for them.
fn pose(ui: &mut Ui, st: &mut Studio) {
    use crate::canvas;
    let Some((_, _, _, own)) = canvas::pose(st) else { return };
    widgets::cluster(ui, |ui| {
        if icons::btn(ui, &ic::FLIP_HORIZONTAL, "Flip horizontally, across the anchor point").clicked() { canvas::flip_op(st, false) }
        if icons::btn(ui, &ic::FLIP_VERTICAL, "Flip vertically, across the anchor point").clicked() { canvas::flip_op(st, true) }
        if own && icons::btn(ui, &ic::PIVOT_CURSOR, "Put the anchor point back in the centre").clicked() { canvas::set_anchor(st, None) }
    });
    let mut held = false;
    let room = if st.active_kind() == Some(LevelKind::Vector) { 1040.0 } else { 800.0 };
    if ui.layout().is_horizontal() && ui.clip_rect().width() < room {
        icons::menu(ui, &ic::CON_TRANSFORM, "Transform", |ui| {
            ui.set_width(190.0);
            // The numbers look like fields, not like lines of a menu.
            ui.visuals_mut().widgets.inactive.weak_bg_fill = theme::widget();
            held = numbers(ui, st)
        });
    } else { held = numbers(ui, st) }
    if !held { canvas::tuned(st) }
}
/// Whether one of the numbers is being dragged.
fn numbers(ui: &mut Ui, st: &mut Studio) -> bool {
    use crate::canvas::{self, Tune};
    let Some((at, size, turn, _)) = canvas::pose(st) else { return false };
    let mut held = false;
    let mut field = |ui: &mut Ui, label: &str, v: f32, d: fn(DragValue<'_>) -> DragValue<'_>, on: bool, tip: &str| {
        let mut n = v;
        // Typed numbers count once finished: "150" is not 1, then 15.
        let f = d(DragValue::new(&mut n).max_decimals(1).speed(0.5).update_while_editing(false));
        let add = |ui: &mut Ui| ui.add_enabled_ui(on, |ui| ui.add_sized([56.0, 24.0], f)).inner;
        let r = if ui.layout().is_horizontal() {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.label(egui::RichText::new(label).color(theme::dim()));
                add(ui)
            }).inner
        } else { widgets::row(ui, label, None, add).0 }.on_hover_text(tip);
        held |= r.dragged();
        r.changed().then_some(n)
    };
    let place = "Place of the anchor point, from the centre of the drawing";
    let (x, y) = (field(ui, "X", at.0, |d| d, true, place), field(ui, "Y", at.1, |d| d, true, place));
    let (w, h) = (
        field(ui, "Width", size.0, |d| d.range(1.0..=20000.0), size.0 > 0.5, "Width in pixels, from the anchor point"),
        field(ui, "Height", size.1, |d| d.range(1.0..=20000.0), size.1 > 0.5, "Height in pixels, from the anchor point"),
    );
    let tip = "Keep the proportions of Width and Height";
    if ui.layout().is_horizontal() { icons::toggle(ui, &mut st.opt.keep_shape, &ic::LINKED, tip); } else { flag(ui, "Keep proportions", &mut st.opt.keep_shape) }
    let a = field(ui, "Rotation", turn, |d| d.suffix("°"), true, "Angle since it was selected, around the anchor point");
    let all = st.opt.keep_shape;
    if x.is_some() || y.is_some() { canvas::tune(st, Tune::Move(x.map_or(0.0, |x| x - at.0), y.map_or(0.0, |y| y - at.1))) }
    if let Some(k) = w.map(|w| w / size.0) { canvas::tune(st, Tune::Scale(k, if all { k } else { 1.0 })) }
    if let Some(k) = h.map(|h| h / size.1) { canvas::tune(st, Tune::Scale(if all { k } else { 1.0 }, k)) }
    if let Some(a) = a { canvas::tune(st, Tune::Turn(a - turn)) }
    held
}
fn flag(ui: &mut Ui, label: &str, v: &mut bool) { crate::widgets::check(ui, v, label); }
fn pick<T: PartialEq + Copy + std::fmt::Debug>(ui: &mut Ui, id: &str, v: &mut T, all: &[T]) {
    egui::ComboBox::from_id_salt(id).width(92.0).selected_text(format!("{v:?}")).show_ui(ui, |ui| {
        for a in all { ui.selectable_value(v, *a, format!("{a:?}")); }
    });
}
fn region(ui: &mut Ui, v: &mut Region, normal: bool) {
    widgets::cluster(ui, |ui| {
        if normal { icons::choice(ui, v, Region::Normal, &ic::TOOL_BRUSH, "Normal"); }
        icons::choice(ui, v, Region::Rect, &ic::PIVOT_BOUNDBOX, "Rectangular");
        icons::choice(ui, v, Region::Freehand, &ic::GREASEPENCIL, "Freehand");
        icons::choice(ui, v, Region::Polyline, &ic::CURVE_PATH, "Polyline (click points, double-click or Enter to close)");
    });
}
const TARGETS: [Target; 3] = [Target::Lines, Target::Areas, Target::Both];

/// Contextual options of the active tool; used by the options bar.
pub fn options(ui: &mut Ui, st: &mut Studio) {
    let kind = st.active_kind();
    let (vector, toonz) = (kind == Some(LevelKind::Vector), kind == Some(LevelKind::Toonz));
    let tool = st.tool;
    if !tool.works_on(kind) { ui.weak("This tool does not work on the current level"); return }
    let o = &mut st.opt;
    match tool {
        Animate => {
            let (f, auto) = (st.frame as f32, st.prefs.auto_key);
            if let Some(ob) = st.project.object_mut(st.obj) {
                use crate::model::{POS_X, POS_Y, ROT, SCALE_X, SCALE_Y};
                for (label, c, w) in [("X", POS_X, 50.0), ("Y", POS_Y, 50.0), ("Scale X", SCALE_X, 50.0), ("Scale Y", SCALE_Y, 50.0), ("Rotation", ROT, 50.0)] {
                    // Each size has its own curve. Linked, a change of one changes the other as much.
                    let twin = match c { SCALE_X => Some(SCALE_Y), SCALE_Y => Some(SCALE_X), _ => None }.filter(|t| st.opt.link_scale && !ob.channels[*t].locked);
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        ui.label(egui::RichText::new(if label == "X" { "Position X" } else { label }).color(theme::dim()));
                        let mut v = ob.channels[c].base(f);
                        let old = v;
                        let d = DragValue::new(&mut v).max_decimals(1).speed(0.5).suffix(match c { SCALE_X | SCALE_Y => "%", ROT => "°", _ => "" });
                        let r = ui.scope(|ui| {
                            if ob.channels[c].animated() { ui.visuals_mut().override_text_color = Some(crate::timeline::ink(&ob.channels[c])) }
                            ui.add_enabled_ui(!ob.channels[c].locked, |ui| ui.add_sized([w, 24.0], d)).inner
                        }).inner;
                        r.context_menu(|ui| if crate::timeline::key_items(ui, &mut ob.channels[c], f) {
                            if let Some(t) = twin {
                                let (here, none) = (ob.channels[c].key_at(f).is_some(), ob.channels[c].keys.is_empty());
                                let y = &mut ob.channels[t];
                                if here { y.key_here(f) } else if none { y.still(f) } else { y.unkey(f) }
                            }
                            ui.close_menu()
                        });
                        if r.changed() {
                            ob.channels[c].put(f, v, auto);
                            // Keeping their proportion.
                            if let Some(t) = twin {
                                let y = ob.channels[t].base(f);
                                let y = if old.abs() > 0.01 { y * v / old } else { v };
                                ob.channels[t].put(f, y, auto);
                            }
                        }
                        if c == SCALE_Y { icons::toggle(ui, &mut st.opt.link_scale, &ic::LINKED, "Change both scales together"); }
                    });
                }
            }
            let o = &mut st.opt;
            widgets::cluster(ui, |ui| for (m, i, t) in [
                (AnimMode::All, &ic::CON_TRANSFORM, "Move, rotate and scale"), (AnimMode::Move, &ic::TOOL_ANIMATE_POSITION, "Position"), (AnimMode::Rotate, &ic::CON_ROTLIKE, "Rotation"),
                (AnimMode::Scale, &ic::CON_SIZELIKE, "Scale"), (AnimMode::Shear, &ic::MOD_WARP, "Shear"), (AnimMode::Center, &ic::PIVOT_CURSOR, "Center"),
            ] { icons::choice(ui, &mut o.anim, m, i, t); });
            flag(ui, "Lock X", &mut o.lock_x);
            flag(ui, "Lock Y", &mut o.lock_y);
            flag(ui, "Global key", &mut o.global_key);
            flag(ui, "Auto select", &mut o.auto_select);
        }
        Select => {
            region(ui, &mut o.select, false);
            pose(ui, st);
            let o = &mut st.opt;
            if vector {
                flag(ui, "Include intersecting", &mut o.include_touching);
                flag(ui, "Preserve thickness", &mut o.keep_width);
                let sel = st.view.selected.clone();
                if !sel.is_empty() {
                    let style = st.style;
                    let mut act = 0;
                    widgets::cluster(ui, |ui| for (k, i, t) in [
                        (1, &ic::MATERIAL, "Apply current style"), (2, &ic::LINKED, "Group"), (3, &ic::UNLINKED, "Ungroup"),
                        (4, &ic::TRIA_UP, "Bring to front"), (5, &ic::TRIA_DOWN, "Send to back"), (6, &ic::TRASH, "Delete"),
                    ] { if icons::btn(ui, i, t).clicked() { act = k } });
                    if act > 0 { crate::canvas::edit_selection(st, &sel, act, style) }
                }
            } else {
                if st.view.float.is_some() {
                    if icons::labeled(ui, &ic::CHECKMARK, "Apply  (Enter)").clicked() { crate::canvas::drop_float(st) }
                    if icons::btn(ui, &ic::TRASH, "Delete selected pixels").clicked() { st.view.float = None }
                }
            }
        }
        Brush | Geometric if vector || toonz => {
            if tool == Geometric { geometric(ui, o) }
            if tool == Geometric && vector { size_field(ui, &mut o.size, 0.5, 300.0, &mut st.prefs.size_marks) } else { size(ui, st) }
            let o = &mut st.opt;
            if toonz { num(ui, "Hardness", &mut o.hardness, 0.0, 1.0) }
            if tool == Brush {
                if vector { num(ui, "Accuracy", &mut o.accuracy, 1.0, 100.0) }
                num(ui, "Smooth", &mut o.smooth, 0.0, 50.0);
                icons::toggle(ui, &mut o.pressure, &ic::STYLUS_PRESSURE, "Pressure");
            }
            if vector {
                flag(ui, "Draw under", &mut o.under);
                if tool == Brush { flag(ui, "Auto close", &mut o.auto_close) }
                flag(ui, "Auto fill", &mut o.auto_fill);
                flag(ui, "Auto group", &mut o.auto_group);
            } else {
                flag(ui, "Lock alpha", &mut o.lock_alpha);
                flag(ui, "Draw under", &mut o.under);
            }
        }
        Eraser => {
            region(ui, &mut o.erase, true);
            let normal = o.erase == Region::Normal;
            if normal && (vector || toonz) { size(ui, st) }
            let o = &mut st.opt;
            if normal {
                if toonz { num(ui, "Hardness", &mut o.hardness, 0.0, 1.0) }
            } else {
                flag(ui, "Invert", &mut o.invert);
                flag(ui, "Frame range", &mut o.frame_range);
            }
            if normal && (vector || toonz) { num(ui, "Smooth", &mut st.eraser.smoothing, 0.0, 0.95) }
            let o = &mut st.opt;
            if toonz { pick(ui, "erase", &mut o.erase_target, &TARGETS) }
            if vector || toonz { flag(ui, "Selective", &mut o.erase_selective) }
            if !vector && !toonz && o.erase == Region::Normal { brush(ui, st) }
        }
        Brush | Geometric => {
            if tool == Geometric { geometric(ui, o) }
            if tool == Brush {
                flag(ui, "Lock alpha", &mut o.lock_alpha);
                flag(ui, "Paint behind", &mut o.behind);
            }
            brush(ui, st);
        }
        PaintBrush => {
            size_field(ui, &mut o.size, 0.5, 300.0, &mut st.prefs.size_marks);
            if toonz {
                pick(ui, "paint", &mut o.paint_target, &TARGETS);
                flag(ui, "Only empty areas", &mut o.fill_selective);
            } else { num(ui, "Hardness", &mut o.hardness, 0.0, 1.0) }
        }
        Type => {
            use crate::text_tool::{font, Align};
            let l = &mut o.look;
            let choices = |ui: &mut Ui, l: &mut crate::text_tool::Look| {
                ui.spacing_mut().item_spacing.x = 3.0;
                let letter = |ui: &mut Ui, on: &mut bool, t: egui::RichText, tip: &str| if ui.add(egui::Button::new(t).min_size(egui::vec2(26.0, 26.0)).rounding(8.0).selected(*on)).on_hover_text(tip).clicked() { *on = !*on };
                letter(ui, &mut l.bold, egui::RichText::new("B").strong(), "Bold");
                letter(ui, &mut l.italic, egui::RichText::new("I").italics(), "Italic");
                ui.add_space(4.0);
                for (a, tip) in [(Align::Left, "Left"), (Align::Center, "Centred"), (Align::Right, "Right")] {
                    let (r, resp) = ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::click());
                    let on = l.align == a;
                    ui.painter().rect_filled(r, 8.0, if on { theme::accent() } else if resp.hovered() { theme::hover() } else { egui::Color32::TRANSPARENT });
                    for (i, w) in [14.0, 8.0, 12.0].into_iter().enumerate() {
                        let x = match a { Align::Left => -7.0, Align::Center => -w / 2.0, Align::Right => 7.0 - w };
                        let p = r.center() + egui::vec2(x, i as f32 * 4.5 - 4.5);
                        ui.painter().line_segment([p, p + egui::vec2(w, 0.0)], egui::Stroke::new(1.6_f32, if on { theme::on_accent() } else { theme::text() }));
                    }
                    if resp.on_hover_text(tip).clicked() { l.align = a }
                }
            };
            font(ui, l);
            if ui.layout().is_horizontal() { ui.scope(|ui| choices(ui, l)); } else { ui.horizontal(|ui| choices(ui, l)); }
            num(ui, "Size", &mut l.size, 4.0, 2000.0);
            num(ui, "Lines", &mut l.line, 0.5, 3.0);
            num(ui, "Letters", &mut l.track, -50.0, 200.0);
            flag(ui, "Vertical", &mut l.vertical);
            ui.weak(if st.view.text.is_some() { "Esc to finish" } else { "Click to place text" });
        }
        Fill => {
            region(ui, &mut o.fill, true);
            if vector || toonz { pick(ui, "fillt", &mut o.fill_target, &TARGETS) }
            let mut g = o.gap as f32;
            num(ui, "Close gaps", &mut g, 0.0, 100.0);
            o.gap = g as u32;
            if !vector && !toonz { let mut t = o.tolerance as f32; num(ui, "Tolerance", &mut t, 0.0, 255.0); o.tolerance = t as u8 }
            flag(ui, "Selective", &mut o.fill_selective);
            if !vector {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut o.fill_all, false, "Active Layer Only").on_hover_text("Only this layer's lines bound the fill");
                    ui.selectable_value(&mut o.fill_all, true, "Sample All Layers").on_hover_text("The lines of every visible layer bound the fill, which is still painted on this layer: colour on its own layer under the ink");
                });
            }
            flag(ui, "Frame range", &mut o.frame_range);
        }
        Tape => {
            if vector {
                pick(ui, "tape", &mut o.tape, &[TapeMode::EndToEnd, TapeMode::EndToLine, TapeMode::LineToLine]);
                flag(ui, "Rectangular", &mut o.tape_rect);
                flag(ui, "Join", &mut o.tape_join);
                flag(ui, "Smooth", &mut o.tape_smooth);
            } else { num(ui, "Angle", &mut o.tape_angle, 1.0, 180.0) }
            num(ui, "Distance", &mut o.tape_dist, 1.0, 200.0);
        }
        Finger => num(ui, "Size", &mut o.finger, 2.0, 300.0),
        Pinch => { num(ui, "Size", &mut o.pinch, 1.0, 2000.0); num(ui, "Corner", &mut o.corner, 1.0, 180.0) }
        Pump => num(ui, "Size", &mut o.pump, 2.0, 600.0),
        Magnet => num(ui, "Size", &mut o.magnet, 10.0, 1000.0),
        Iron => num(ui, "Size", &mut o.iron, 4.0, 400.0),
        Bender => { ui.weak("Draw a hinge across the lines, then drag on the side to bend"); }
        Cutter => flag(ui, "Snap at intersections", &mut o.cut_snap),
        ControlPoint => {
            let has = st.view.cp.is_some_and(|c| c.1.is_some());
            let mut act = 0;
            if ui.add_enabled(has, icons::button(ui, &ic::HANDLE_ALIGNED, "Smooth")).clicked() { act = 1 }
            if ui.add_enabled(has, icons::button(ui, &ic::HANDLE_VECTOR, "Corner")).clicked() { act = 2 }
            if ui.add_enabled(has, icons::button(ui, &ic::X, "Delete point")).clicked() { act = 3 }
            if act > 0 { crate::canvas::edit_node(st, act) }
            ui.weak("Ctrl+click the line to add a point");
        }
        Skeleton => {
            widgets::cluster(ui, |ui| for (m, i, t) in [(SkelMode::Build, &ic::BONE_DATA, "Build"), (SkelMode::Animate, &ic::ARMATURE_DATA, "Pose"), (SkelMode::Ik, &ic::CON_KINEMATIC, "IK")] {
                let mut on = o.skel == m;
                if icons::toggle_labeled(ui, &mut on, i, t).clicked() { o.skel = m }
            });
            ui.weak(match o.skel {
                SkelMode::Build => "Drag a joint to move it; Ctrl+drag from a child to its parent to link",
                SkelMode::Animate => "Drag to rotate the nearest bone; Shift+drag moves it",
                SkelMode::Ik => "Drag a bone to pose its chain; Ctrl+click pins a joint",
            });
        }
        OutOfPeg => crate::pegs::options(ui, st),
        Hook => { ui.weak("Click to add, drag to move, Ctrl+click to delete"); }
        Tracker => {
            num(ui, "Area", &mut o.track, 7.0, 151.0);
            flag(ui, "Frame range", &mut o.frame_range);
            ui.weak("Click a feature: it is tracked forward into a new hook");
        }
        StylePicker => {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut o.pick_image, false, "Active Layer").on_hover_text("The colour or the style drawn on this layer, without the other layers or the effects  (K)");
                ui.selectable_value(&mut o.pick_image, true, "Image").on_hover_text("The colour seen in the final image, with every layer and effect  (R)\nOn a vector or Toonz Raster layer, the current style takes this colour");
            });
            if !o.pick_image && (vector || toonz) { pick(ui, "spick", &mut o.paint_target, &TARGETS) }
        }
        Ruler => { if let Some((a, b)) = st.view.ruler {
            let (x, y) = (b.0 - a.0, b.1 - a.1);
            ui.label(format!("{:.1} px   {:.1}°   dx {:.1}   dy {:.1}", x.hypot(y), y.atan2(x).to_degrees(), x, y));
        } else { ui.weak("Drag to measure"); } }
        Rotate => if icons::labeled(ui, &ic::LOOP_BACK, "Reset").on_hover_text("Turn the view back upright  (Ctrl Shift Space)").clicked() { st.view.turn_to(0.0) },
        Hand | Zoom => if icons::labeled(ui, &ic::ZOOM_ALL, "Fit").clicked() { st.view.whole() },
    }
}

fn geometric(ui: &mut Ui, o: &mut Opts) {
    widgets::cluster(ui, |ui| for (s, i, t) in [
        (Shape::Rectangle, &ic::MESH_PLANE, "Rectangle"), (Shape::Circle, &ic::MESH_CIRCLE, "Circle"), (Shape::Ellipse, &ic::CURVE_BEZCIRCLE, "Ellipse"),
        (Shape::Line, &ic::LINE_DATA, "Line"), (Shape::Polyline, &ic::CURVE_PATH, "Polyline"), (Shape::Arc, &ic::SPHERECURVE, "Arc"), (Shape::Polygon, &ic::MESH_UVSPHERE, "Polygon"),
    ] { icons::choice(ui, &mut o.shape, s, i, t); });
    if o.shape == Shape::Polygon { ui.add(DragValue::new(&mut o.sides).range(3..=15).prefix("Sides ")); }
}

fn brush(ui: &mut Ui, st: &mut Studio) {
    if st.tool == Eraser {
        // The eraser's own settings; the preset only lends its stamp.
        let own = st.brushes[st.brush_index()].erase_own;
        size(ui, st);
        let e = &mut st.eraser;
        num(ui, "Opacity", &mut e.opacity, 0.01, 1.0);
        if !own { num(ui, "Hardness", &mut e.hardness, 0.0, 1.0) }
        num(ui, "Flow", &mut e.flow, 0.01, 1.0);
        num(ui, "Smooth", &mut e.smoothing, 0.0, 0.95);
        pressure(ui, st);
        return;
    }
    size(ui, st);
    let i = st.brush_index();
    let b = &mut st.brushes[i];
    num(ui, "Opacity", &mut b.opacity, 0.01, 1.0);
    num(ui, "Hardness", &mut b.hardness, 0.0, 1.0);
    num(ui, "Flow", &mut b.flow, 0.01, 1.0);
    num(ui, "Smooth", &mut b.smoothing, 0.0, 0.95);
    if st.tool == Brush { pick(ui, "bmode", &mut b.blend, &Blend::ALL) }
    pressure(ui, st);
}
/// Size of the tool in hand, read and written where Hold B / E, [ ], the cursor and the stroke
/// all take it.
fn size(ui: &mut Ui, st: &mut Studio) {
    let mut v = crate::canvas::tool_size(st);
    let old = v;
    let (a, b) = if crate::canvas::uses_presets(st) { (1.0, 600.0) } else { (0.5, 300.0) };
    size_field(ui, &mut v, a, b, &mut st.prefs.size_marks);
    if v != old { crate::canvas::set_tool_size(st, v) }
}
/// Pen pressure on or off for this tool, the mouse's stand-in, and where pressure comes from.
fn pressure(ui: &mut Ui, st: &mut Studio) {
    ui.horizontal(|ui| {
        crate::widgets::check(ui, &mut st.opt.pressure, "Pen pressure").on_hover_text("Size, opacity and flow follow the pen's pressure, as the brush's dynamics say.");
        icons::toggle(ui, &mut st.simulate_pressure, &ic::STYLUS_PRESSURE, "Simulate pressure from speed (mouse)");
    });
    let src = if st.view.pen_src.is_empty() { "no pen pressure received yet" } else { st.view.pen_src };
    ui.weak(format!("Pressure from: {src}"));
}

//! Open workspace: one full-window canvas with floating panels above it.
use crate::app::Studio;
use crate::widgets::List;
use crate::icon_data as ic;
use crate::icons::{self, Icon};
use crate::prefs::{Kind, Layout, Prefs, Zone};
use crate::tools::{self, Tool};
use crate::{brush_panel, canvas, curve_editor, node_editor, panels, theme, timeline, widgets};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Id, Order, Pos2, Rect, Sense, Ui};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Editor { Viewport, Timeline, Xsheet, Graph, Nodes }
#[cfg(test)]
impl Editor { pub const ALL: [Editor; 5] = [Editor::Viewport, Editor::Timeline, Editor::Xsheet, Editor::Graph, Editor::Nodes]; }
pub fn content(ui: &mut Ui, e: Editor, st: &mut Studio) {
    match e {
        Editor::Viewport => canvas::ui(ui, st),
        Editor::Timeline => timeline::timeline(ui, st),
        Editor::Xsheet => timeline::xsheet(ui, st),
        Editor::Graph => curve_editor::ui(ui, st),
        Editor::Nodes => node_editor::ui(ui, st),
    }
}

#[derive(Clone, Copy, PartialEq, Hash, Eq, Debug, Serialize, Deserialize)]
pub enum Side { Color, Brushes, Properties, Stage, Scene, Curve, Node, Timeline, Xsheet, Graph, Onion }
impl Side {
    pub const ALL: [Side; 11] = [Side::Color, Side::Brushes, Side::Properties, Side::Stage, Side::Scene, Side::Curve, Side::Node, Side::Timeline, Side::Xsheet, Side::Graph, Side::Onion];
    /// Editors that fill whatever room they get.
    pub fn wide(self) -> bool { matches!(self, Side::Timeline | Side::Xsheet | Side::Graph) }
    /// Name, icon and the colour the icon is drawn in: the same grey for every panel.
    fn info(self) -> (&'static str, &'static Icon, Color32) {
        let (n, i, _) = self.tint();
        (n, i, theme::icon())
    }
    fn tint(self) -> (&'static str, &'static Icon, Color32) {
        match self {
            Side::Color => ("Color", &ic::COLOR, Color32::from_rgb(0xe8, 0x6f, 0x9a)),
            Side::Brushes => ("Brushes", &ic::BRUSHES_ALL, Color32::from_rgb(0xe8, 0xc5, 0x4a)),
            Side::Properties => ("Properties", &ic::MESH_CUBE, Color32::from_rgb(0xed, 0x95, 0x4d)),
            Side::Stage => ("Stage", &ic::OUTLINER, Color32::from_rgb(0x6f, 0xcf, 0x8e)),
            Side::Scene => ("Scene", &ic::SCENE_DATA, Color32::from_rgb(0xb9, 0xb9, 0xc4)),
            Side::Curve => ("Curve", &ic::FCURVE, Color32::from_rgb(0x58, 0xc7, 0xc2)),
            Side::Node => ("Node", &ic::NODETREE, Color32::from_rgb(0xb4, 0x8b, 0xe8)),
            Side::Timeline => ("Timeline", &ic::TIME, Color32::from_rgb(0x6f, 0xa8, 0xe8)),
            Side::Xsheet => ("Xsheet", &ic::SPREADSHEET, Color32::from_rgb(0x9c, 0xcf, 0x5a)),
            Side::Graph => ("Graph Editor", &ic::GRAPH, Color32::from_rgb(0xe0, 0x7b, 0x6a)),
            Side::Onion => ("Onion skin", &ic::ONIONSKIN_ON, Color32::from_rgb(0xe8, 0x8f, 0x8f)),
        }
    }
}

pub const GAP: f32 = 10.0;
/// Width of the button of a page, when there is room.
const TAB: f32 = 106.0;
/// Width of the menus, spread out.
const MENU: f32 = 318.0;
const TOP: f32 = 42.0;
const STRIP: f32 = 42.0;
const PAD: f32 = 6.0;
const SEP: f32 = 9.0;
pub const MIN_SIZE: [f32; 2] = [1040.0, 660.0];
/// The least the interface scale may leave, in points: tighter, and everything still fits. A tablet
/// has little more than `MIN_SIZE`, and could not be enlarged at all.
pub const LEAST: [f32; 2] = [860.0, 500.0];
const UPPER_MIN: f32 = 290.0;
/// Playback bar.
const SLIM: f32 = 54.0;
/// Narrowest and widest left and right stacks.
const LIMITS: [(f32, f32); 2] = [(210.0, 900.0), (230.0, 900.0)];
const VIEW: egui::Vec2 = vec2(258.0, 38.0);

fn cell(labels: bool) -> egui::Vec2 { if labels { vec2(48.0, 42.0) } else { vec2(34.0, 33.0) } }

/// Where everything goes for a window size. Pure, so it can be tested at any size.
#[derive(Clone, Debug)]
pub struct Plan {
    pub menu: Rect, pub modes: Rect, pub view: Rect, pub left: Rect, pub tools: Rect, pub right: Rect, pub options: Rect,
    /// Docked cards, and the playback bar shown when none of them carries the playback controls.
    pub bottom: Rect, pub play: Rect,
    /// What the panels leave free.
    pub free: Rect,
    pub cols: usize,
    /// Width of the button of a page; without its name when it is narrow.
    pub tab: f32,
}
fn tools_size(groups: &[Vec<Tool>], cols: usize, labels: bool) -> egui::Vec2 {
    let c = cell(labels);
    let rows: usize = groups.iter().map(|g| g.len().div_ceil(cols)).sum();
    vec2(cols as f32 * c.x, rows.max(1) as f32 * c.y + groups.len().saturating_sub(1) as f32 * SEP) + vec2(PAD, PAD) * 2.0
}
/// The playback controls live in the first open Timeline or Graph Editor docked at the bottom.
fn host(p: &Prefs) -> Option<Side> { p.docked(Zone::Bottom).iter().copied().find(|s| matches!(s, Side::Timeline | Side::Graph) && !p.folded(*s)) }
/// A zone without cards takes no room at all (its rectangle is empty). A stack holding the Xsheet
/// runs over the full height.
pub fn plan(w: f32, h: f32, p: &Prefs) -> Plan { plan_with(w, h, p, 0.0) }
/// `lead`: room kept on the left of the menus for the buttons of the window, on a Mac.
fn plan_with(w: f32, h: f32, p: &Prefs, lead: f32) -> Plan {
    let r = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(pos2(x0, y0), pos2(x1.max(x0 + 1.0), y1.max(y0 + 1.0)));
    let y = GAP + TOP + GAP;
    let dock = p.docked(Zone::Bottom);
    let slim = if host(p).is_none() { SLIM } else { 0.0 };
    let max = (h - GAP - y - GAP - UPPER_MIN - if slim > 0.0 { slim + GAP } else { 0.0 }).max(90.0);
    let bh = if dock.is_empty() { 0.0 } else if dock.iter().all(|s| p.folded(*s)) { HEAD } else { p.cur().bottom.clamp(170.0_f32.min(max), max) };
    let play_top = h - GAP - slim;
    let foot = if slim > 0.0 { play_top - GAP } else { h - GAP };
    let top = foot - bh;
    let end = if bh > 0.0 { top - GAP } else { foot };
    let groups = p.shown();
    let auto = (2..=12).find(|c| tools_size(&groups, *c, p.labels).y <= end - y).unwrap_or(12);
    let cols = if p.cols > 0 { p.cols } else { auto };
    let ts = tools_size(&groups, cols, p.labels);
    // Side panels shrink before the canvas gets too narrow.
    let room = w - GAP * 5.0 - ts.x - 250.0;
    let left_w = if p.list(false).is_empty() { 0.0 } else { p.cur().widths[0].clamp(LIMITS[0].0, LIMITS[0].1) };
    let right_w = if p.list(true).is_empty() { 0.0 } else { p.cur().widths[1].clamp(LIMITS[1].0, LIMITS[1].1) };
    let (tall_l, tall_r) = (p.list(false).contains(&Side::Xsheet), p.list(true).contains(&Side::Xsheet));
    let k = (room / (left_w + right_w).max(1.0)).min(1.0);
    let (lw, rw) = (left_w * k, right_w * k);
    let x1 = if rw > 0.0 { w - GAP - rw - GAP } else { w - GAP };
    let (bx0, bx1) = (if tall_l && lw > 0.0 { GAP + lw + GAP } else { GAP }, if tall_r { x1 } else { w - GAP });
    let bottom = if bh > 0.0 { r(bx0, top, bx1, foot) } else { Rect::from_min_size(pos2(bx0, foot), vec2(0.0, 0.0)) };
    let play = if slim > 0.0 { r(bx0, play_top, bx1, h - GAP) } else { Rect::from_min_size(pos2(bx0, h - GAP), vec2(0.0, 0.0)) };
    let left = if lw > 0.0 { r(GAP, y, GAP + lw, if tall_l { h - GAP } else { end }) } else { Rect::from_min_size(pos2(GAP, y), vec2(0.0, 0.0)) };
    // Snug next to the left panel.
    let tx = if lw > 0.0 { left.max.x + 6.0 } else { GAP };
    let tools = r(tx, y, tx + ts.x, (y + ts.y).min(end));
    let right = if rw > 0.0 { r(w - GAP - rw, GAP, w - GAP, if tall_r { h - GAP } else { end }) } else { Rect::from_min_size(pos2(w - GAP, GAP), vec2(0.0, 0.0)) };
    // Top row: menus, modes, tool properties, then the right panel, which starts at the top too.
    // The menus are spread out, unless the window is too narrow for the tool properties then.
    let menu = r(GAP, GAP, GAP + lead + if x1 - lead < 1000.0 { 248.0 } else { MENU }, GAP + TOP);
    // The names of the pages narrow down when there are many, then only the icons stay, then they scroll.
    let (n, space) = (p.tabs().len() as f32, x1 - menu.max.x - GAP * 2.0);
    let tab = ((space - 320.0 - 12.0) / n - 4.0).min(TAB);
    let compact = tab < 84.0;
    let tab = if compact { 36.0 } else { tab };
    let mw = if compact { (n * 38.0 + 24.0).min((space - 120.0).max(176.0)) } else { n * (tab + 4.0) + 12.0 };
    let modes = r(menu.max.x + GAP, GAP, menu.max.x + GAP + mw, GAP + TOP);
    let options = r(modes.max.x + GAP, GAP, x1, GAP + TOP);
    let x0 = tools.max.x + GAP;
    let view = r(x1 - VIEW.x.min(x1 - x0), y, x1, y + VIEW.y);
    Plan { menu, modes, view, left, tools, right, options, bottom, play, free: r(x0, view.max.y + GAP, x1, end), cols, tab }
}

pub struct Workspace {
    /// Page being renamed, its text, and whether the field still needs the focus.
    pub rename: Option<(usize, String, bool)>,
    /// The page on screen has just changed: its button comes into view.
    seek: bool,
    /// The last page deleted, with the place it had.
    gone: Option<(usize, Layout)>,
    /// Page being dragged to another place in the bar.
    /// Where it is held, from its left edge.
    held: Option<(usize, f32)>,
    /// The buttons of the pages as they are drawn, in the order of the pages.
    tabs: Vec<Tab>,
    last_tab: u32,
    /// Buttons of deleted pages, on their way out.
    leaving: Vec<(Tab, String, Kind)>,
    /// How far the colour of the page on screen still is from its button, and where it was last drawn.
    /// Its left and right edges, each with its speed.
    pill: [(f32, f32); 2],
    lit: Option<(u32, [f32; 2])>,
    /// Right edge of the bar of the pages and its speed, with the edges it depends on.
    edge: Option<(f32, f32, [f32; 2])>,
    /// Asked from the buttons of the pages, done as the next frame starts: the panels of this one
    /// already have their places.
    ask: Option<PageAsk>,
    toast: (String, f64),
    pub customize: Option<Pos2>,
    scale_edit: Option<f32>,
    /// Card to unfold.
    pub reveal: Option<Side>,
    /// Cards drawn last frame: which, in which zone, where.
    pub cards: Vec<(Side, Zone, Rect)>,
    /// How far each card is scrolled.
    pub scrolls: std::collections::HashMap<Side, f32>,
    tab: usize,
    capture: Option<String>,
    filter: String,
}

/// Tabs of the preferences.
const TABS: [(&str, &Icon); 6] = [("Interface", &ic::WINDOW), ("Drawing", &ic::GREASEPENCIL), ("Viewport", &ic::ZOOM_IN), ("System", &ic::PREFERENCES), ("Shortcuts", &ic::KEYFRAME_HLT), ("Addons", &ic::NODE)];
const KEYS: usize = 4;
const ADDONS: usize = 5;

impl Workspace {
    pub fn new() -> Self {
        Workspace { rename: None, seek: false, gone: None, held: None, tabs: vec![], last_tab: 0, leaving: vec![], pill: [(0.0, 0.0); 2], lit: None, edge: None, ask: None, toast: (String::new(), -10.0), customize: None, scale_edit: None, reveal: None, cards: vec![], scrolls: Default::default(), tab: 0, capture: None, filter: String::new() }
    }
    /// A shortcut is being typed: keys must not run commands.
    pub fn capturing(&self) -> bool { self.capture.is_some() }
    #[cfg(test)]
    pub fn capture(&mut self, id: &str) { (self.tab, self.capture) = (KEYS, Some(id.into())) }

    /// Go to the first page made for this editor.
    pub fn focus(&mut self, e: Editor, st: &mut Studio) {
        let kind = match e { Editor::Xsheet => Kind::Xsheet, Editor::Graph => Kind::Animate, Editor::Nodes => Kind::Compose, _ => Kind::Draw };
        match st.prefs.pages.iter().position(|l| l.kind == kind) {
            Some(i) => self.go(i, st),
            None => st.status = format!("The {} page was deleted. Right-click a page to add it again.", kind.name()),
        }
    }
    /// Go to a page.
    pub fn go(&mut self, i: usize, st: &mut Studio) {
        st.prefs.page = i.min(st.prefs.pages.len() - 1);
        self.seek = true;
        // The compositor shows the finished picture: nothing half-edited may stay behind.
        if st.prefs.cur().kind.nodes() { canvas::finish_text(st); canvas::drop_float(st); st.view.hover = false }
        st.view.fit = true;
        st.nodes.home();
    }

    pub fn show(&mut self, ctx: &egui::Context, st: &mut Studio, menu: &mut dyn FnMut(&mut Ui, &mut Studio)) {
        theme::set_theme(ctx, st.prefs.theme);
        theme::set_accent(ctx, st.prefs.accent);
        if st.follow_style() { ctx.request_repaint() }
        st.prefs_capture = self.capturing();
        node_editor::follow(st);
        st.sheet.over_layers = false;
        if let Some(a) = self.ask.take() { self.change_pages(a, st) }
        let full = ctx.screen_rect();
        #[cfg(target_os = "macos")]
        let lead = crate::mac_window::buttons(ctx, GAP + TOP / 2.0);
        #[cfg(not(target_os = "macos"))]
        let lead = 0.0;
        let mut p = plan_with(full.width(), full.height(), &st.prefs, lead);
        // The bar of the pages grows and shrinks as its buttons do; the window and the panels resize at once.
        let (room, sides) = (p.modes.width() - 10.0, [p.modes.min.x, p.options.max.x]);
        let (mut edge, mut speed, was) = self.edge.unwrap_or((p.modes.max.x, 0.0, sides));
        if was != sides { (edge, speed) = (p.modes.max.x, 0.0) }
        if push(&mut edge, &mut speed, p.modes.max.x, ctx.input(|i| i.stable_dt).min(0.05), PUSH, 1.0) { ctx.request_repaint() }
        self.edge = Some((edge, speed, sides));
        (p.modes.max.x, p.options.min.x) = (edge, edge + GAP);
        if let Some(s) = self.reveal.take() { st.prefs.now().folded.retain(|x| *x != s) }
        let nodes = st.prefs.cur().kind.nodes();
        let mut ins = [p.free.min.x, p.free.min.y, full.max.x - p.free.max.x, full.max.y - p.free.max.y];
        if nodes {
            // The node toolbar and the preview card take their share too.
            ins[2] += preview_size(st, &p).x + GAP;
        }
        egui::CentralPanel::default().frame(egui::Frame::none().fill(theme::canvas())).show(ctx, |ui| {
            st.insets = ins;
            content(ui, if nodes { Editor::Nodes } else { Editor::Viewport }, st);
        });
        st.insets = [0.0; 4];
        if nodes { preview(ctx, st, &p) }

        float(ctx, "menu", p.menu, 5.0, |ui| bar(ui, |ui| {
            #[cfg(target_os = "macos")]
            crate::mac_window::caption(&ui.interact(ui.max_rect(), ui.id().with("caption"), Sense::click_and_drag()));
            ui.add_space(lead);
            let wide = p.menu.width() >= MENU + lead;
            ui.spacing_mut().button_padding = if wide { vec2(10.0, 6.0) } else { vec2(5.0, 6.0) };
            if wide { ui.spacing_mut().item_spacing.x = 6.0 }
            menu(ui, st)
        }));
        float(ctx, "modes", p.modes, 5.0, |ui| self.modes(ui, st, p.tab, room));
        float(ctx, "viewpill", p.view, 5.0, |ui| bar(ui, |ui| canvas::header(ui, st)));
        float(ctx, "tools", p.tools, PAD, |ui| {
            egui::ScrollArea::vertical().id_salt("toolscroll").auto_shrink(false).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show_list(ui, |ui| self.toolbar(ui, st, p.cols));
            let e = Rect::from_min_max(pos2(p.tools.max.x - 6.0, p.tools.min.y), p.tools.max);
            ui.set_clip_rect(p.tools);
            let g = ui.interact(e, ui.id().with("cols"), Sense::click_and_drag());
            let hot = g.hovered() || g.dragged();
            ui.painter().rect_filled(Rect::from_center_size(pos2(p.tools.max.x - 3.0, p.tools.center().y), vec2(2.5, 30.0)), 1.2, if hot { theme::accent() } else { theme::outline() });
            if hot { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal) }
            if let (true, Some(q)) = (g.dragged(), g.interact_pointer_pos()) {
                st.prefs.cols = ((q.x - p.tools.min.x - PAD) / cell(st.prefs.labels).x).round().clamp(1.0, 8.0) as usize;
            }
            if g.double_clicked() { st.prefs.cols = 0 }
            g.on_hover_text("Drag: one column or a grid. Double-click: automatic.");
        });
        float(ctx, "options", p.options, 5.0, |ui| {
            egui::ScrollArea::horizontal().id_salt("opts").auto_shrink(false).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show_list(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.add_space(6.0);
                    icons::inline(ui, st.shown_tool().info().0);
                    ui.label(egui::RichText::new(st.shown_tool().name()).color(theme::strong()));
                    ui.add_space(6.0);
                    st.as_shown(|st| tools::options(ui, st));
                    ui.add_space(6.0);
                    #[cfg(target_os = "macos")]
                    crate::mac_window::caption(&ui.allocate_response(ui.available_size().max(egui::Vec2::ZERO), Sense::click_and_drag()));
                });
            });
        });
        self.cards.clear();
        let mut drop = None;
        for (right, r) in [(false, p.left), (true, p.right)] { if let Some(x) = self.stack(ctx, st, right, r) { drop = Some(x) } }
        if let Some(x) = self.bottom(ctx, st, p.bottom) { drop = Some(x) }
        if p.play.width() > 0.0 { float(ctx, "play", p.play, 9.0, |ui| self.play_bar(ui, st)) }
        self.drop_on_empty(ctx, st, &p, &mut drop);
        self.floats(ctx, st);
        onion_window(ctx, st);
        if let Some((s, zone, before)) = drop { st.prefs.dock(s, zone, before) }
        // Dropped on the workspace itself, a panel becomes a window of its own.
        else if egui::DragAndDrop::has_payload_of_type::<Side>(ctx) && ctx.input(|i| i.pointer.any_released()) {
            if let (Some(s), Some(q)) = (egui::DragAndDrop::take_payload::<Side>(ctx), ctx.input(|i| i.pointer.latest_pos())) {
                let anchored = [p.left, p.right, p.bottom, p.play, p.tools, p.menu, p.modes, p.options].iter().any(|r| r.contains(q));
                if !anchored && st.prefs.place(*s) != crate::prefs::Place::Float { st.prefs.float(*s, q.x - 140.0, q.y - 14.0) }
            }
        }
        timeline::exposure_window(ctx, st);
        self.customize_window(ctx, st);
        brush_panel::window(ctx, st);
        crate::reference::window(ctx, st);
        self.prefs_window(ctx, st);
        self.toast(ctx, st, &p);
        crate::dialogs::show(ctx, st);
    }

    /// The bar of the pages. Everything in it moves the same way, see `push`, and fades the same way, see
    /// `glide`: the buttons to their places, the colour of the page on screen from one to the next.
    fn modes(&mut self, ui: &mut Ui, st: &mut Studio, w: f32, room: f32) {
        let mut ask = None;
        let (down, at, press, dt) = ui.input(|i| (i.pointer.primary_down(), i.pointer.interact_pos(), i.pointer.press_origin(), i.stable_dt.min(0.05)));
        if !down { self.held = None }
        self.know_tabs(st);
        let shown = st.prefs.tabs();
        let renaming = self.rename.as_ref().map(|r| r.0);
        // The place of each button, from the left of the bar.
        let mut slots: Vec<(usize, f32, f32)> = vec![];
        let mut end = 0.0;
        for i in shown {
            let w = if renaming == Some(i) { w.max(TAB) } else { w };
            slots.push((i, end, w));
            end += w + 4.0;
        }
        let total = (end - 4.0).max(1.0);
        egui::ScrollArea::horizontal().id_salt("pages").auto_shrink(false).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show_list(ui, |ui| ui.horizontal_centered(|ui| {
            let (bar, _) = ui.allocate_exact_size(vec2(total, 30.0), Sense::hover());
            let mut moving = false;
            for (i, t) in self.tabs.iter_mut().enumerate() {
                let slot = slots.iter().find(|s| s.0 == i);
                if let Some((_, x, w)) = slot {
                    if t.x.is_nan() { t.x = *x }
                    if t.w == 0.0 { t.w = *w }
                    let free = self.held.is_none_or(|h| h.0 != i);
                    if free { moving |= push(&mut t.x, &mut t.vx, *x, dt, PUSH, 0.8) }
                    moving |= push(&mut t.w, &mut t.vw, *w, dt, PUSH, 1.0);
                }
                moving |= glide(&mut t.seen, if slot.is_some() { 1.0 } else { 0.0 }, dt);
                moving |= glide(&mut t.lift, if self.held.is_some_and(|h| h.0 == i) { 1.0 } else { 0.0 }, dt);
            }
            for (t, ..) in &mut self.leaving { moving |= glide(&mut t.seen, 0.0, dt) }
            self.leaving.retain(|l| l.0.seen > 0.0);

            // The page being dragged follows the pointer. Its middle over another place, it takes it.
            if let (Some((h, dx)), Some(q)) = (self.held, at) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                let t = &mut self.tabs[h];
                t.vx = 0.0;
                t.x = (q.x - bar.min.x - dx).clamp(0.0, (total - t.w).max(0.0));
                let mid = t.x + t.w / 2.0;
                if let Some(s) = slots.iter().find(|s| s.0 != h && mid >= s.1 && mid <= s.1 + s.2) { ask = Some(PageAsk::Move(h, s.0)) }
                if total > room { ui.scroll_to_rect(Rect::from_min_size(pos2(bar.min.x + t.x, bar.min.y), vec2(t.w, 30.0)), None) }
            }
            // The colour of the page on screen, on its way from the last one.
            let cur = &self.tabs[st.prefs.page];
            let own = [cur.x, cur.x + cur.w];
            if let Some((id, was)) = self.lit { if id != cur.id { for k in 0..2 { self.pill[k].0 = was[k] - own[k] } } }
            // A light smear: the edge in front goes ahead of the one behind, and it thins down as it stretches.
            let right = self.pill[0].0 + self.pill[1].0 < 0.0;
            for (k, (off, speed)) in self.pill.iter_mut().enumerate() { moving |= push(off, speed, 0.0, dt, if (k == 1) == right { 60.0 } else { 42.0 }, 1.0) }
            let at = [own[0] + self.pill[0].0, own[1] + self.pill[1].0];
            self.lit = Some((cur.id, at));
            let thin = ((at[1] - at[0] - cur.w).max(0.0) * 0.05).min(3.0);
            let pill = Rect::from_min_max(pos2(bar.min.x + at[0], bar.min.y + thin), pos2(bar.min.x + at[1], bar.max.y - thin));
            if std::mem::take(&mut self.seek) && total > room {
                if let Some(s) = slots.iter().find(|s| s.0 == st.prefs.page) { ui.scroll_to_rect(Rect::from_min_size(pos2(bar.min.x + s.1, bar.min.y), vec2(s.2, 30.0)), None) }
            }

            let p = ui.painter().clone();
            let place = |t: &Tab| Rect::from_min_size(pos2(bar.min.x + t.x, bar.min.y), vec2(t.w, 30.0));
            let cur = st.prefs.page;
            for (t, name, kind) in &self.leaving { page_button(&p, place(t), page_icon(*kind), name, t.w, theme::soft().gamma_multiply(t.seen)) }
            let label = |p: &egui::Painter, t: &Tab, i: usize, c: Color32| {
                let w = slots.iter().find(|s| s.0 == i).map_or(t.w, |s| s.2);
                page_button(p, place(t), page_icon(st.prefs.pages[i].kind), &st.prefs.pages[i].name, w, c.gamma_multiply(t.seen))
            };
            // The colour, and in it the names in their other ink: they change exactly at its edge.
            let lit = |tabs: &[Tab], only: Option<usize>| {
                p.rect_filled(pill, 10.0, theme::accent());
                let q = p.with_clip_rect(pill.intersect(p.clip_rect()));
                for (i, t) in tabs.iter().enumerate() { if only.is_none_or(|o| o == i) && t.seen > 0.0 && renaming != Some(i) { label(&q, t, i, theme::on_accent()) } }
            };
            // Hovering and names first, all under the colour. The page on screen has no hovering of its own:
            // its grey would mix with the colour on its way.
            let mut resps = vec![];
            for i in 0..self.tabs.len() {
                if self.tabs[i].seen == 0.0 { continue }
                if slots.iter().any(|s| s.0 == i) && renaming != Some(i) {
                    let r = place(&self.tabs[i]);
                    let resp = ui.interact(r, Id::new(("page button", self.tabs[i].id)), Sense::click_and_drag());
                    if resp.clicked() { ask = Some(PageAsk::Go(i)) }
                    if resp.drag_started_by(egui::PointerButton::Primary) { self.held = press.map(|q| (i, q.x - r.min.x)) }
                    // While a page is dragged, no other lights up on its way.
                    let hot = self.held.is_none() && i != cur && resp.hovered();
                    if i == cur { self.tabs[i].hot = 0.0 }
                    moving |= glide(&mut self.tabs[i].hot, if hot { 1.0 } else { 0.0 }, dt);
                    resps.push((i, resp));
                }
                let t = &self.tabs[i];
                if t.lift > 0.0 || renaming == Some(i) { continue }
                p.rect_filled(place(t), 10.0, theme::hover().gamma_multiply(t.hot));
                label(&p, t, i, theme::soft());
            }
            if self.tabs[cur].lift == 0.0 { lit(&self.tabs, None) }
            // The one in hand, or just let go, over the others.
            let mut up: Vec<usize> = (0..self.tabs.len()).filter(|i| self.tabs[*i].lift > 0.0 && renaming != Some(*i)).collect();
            up.sort_by(|a, b| self.tabs[*a].lift.total_cmp(&self.tabs[*b].lift));
            for i in up {
                let (r, k) = (place(&self.tabs[i]), self.tabs[i].lift);
                p.rect_filled(r.translate(vec2(0.0, 2.0 * k)).expand(1.0), 11.0, Color32::from_black_alpha((90.0 * k) as u8));
                p.rect(r, 10.0, theme::mix(theme::panel(), theme::hover(), k), egui::Stroke::new(1.0_f32, theme::outline().gamma_multiply(k)));
                label(&p, &self.tabs[i], i, theme::soft());
                if i == cur { lit(&self.tabs, Some(i)) }
            }
            if let Some(i) = renaming.filter(|i| *i < self.tabs.len()) { let r = place(&self.tabs[i]); self.rename_field(ui, st, r) }
            for (i, resp) in resps {
                if self.held.is_some() { break }
                let l = &st.prefs.pages[i];
                let resp = resp.on_hover_text(format!("{}\n{}\nDrag to change its place\nRight-click to rename, duplicate, hide, add or delete", l.name, base(l.kind)));
                resp.context_menu(|ui| if let Some(a) = self.page_menu(ui, st, i) { ask = Some(a); ui.close_menu() });
            }
            if moving { ui.ctx().request_repaint() }
        }));
        if ask.is_some() { self.ask = ask; ui.ctx().request_repaint() }
    }
    #[cfg(test)]
    pub fn bar(&self) -> String { format!("{:?} {:?} {:?} {:?}", self.tabs, self.pill, self.lit, self.leaving.len()) }
    /// Nothing in the bar of the pages moves, and no button is lit but the one under the pointer.
    #[cfg(test)]
    pub fn at_rest(&self, page: usize) -> bool {
        let mut x = 0.0;
        let still = self.tabs.iter().filter(|t| t.seen > 0.0).all(|t| { let ok = t.seen == 1.0 && t.lift == 0.0 && t.x == x; x += t.w + 4.0; ok });
        still && self.pill.iter().all(|p| p.0 == 0.0) && self.leaving.is_empty() && self.lit.is_some_and(|l| l.0 == self.tabs[page].id) && self.tabs.iter().filter(|t| t.hot > 0.0).count() <= 1
    }
    /// One `Tab` for each page. The first time, or if the pages were all replaced, they are simply there.
    fn know_tabs(&mut self, st: &Studio) {
        if self.tabs.len() == st.prefs.pages.len() { return }
        self.tabs.clear();
        self.leaving.clear();
        (self.held, self.lit, self.pill) = (None, None, [(0.0, 0.0); 2]);
        for i in 0..st.prefs.pages.len() {
            let t = self.new_tab(f32::NAN);
            self.tabs.push(Tab { seen: if st.prefs.tabs().contains(&i) { 1.0 } else { 0.0 }, ..t });
        }
    }
    /// A button that is about to appear, from there or at its own place.
    fn new_tab(&mut self, x: f32) -> Tab { self.last_tab += 1; Tab { id: self.last_tab, x, w: 0.0, vx: 0.0, vw: 0.0, seen: 0.0, hot: 0.0, lift: 0.0 } }
    fn rename_field(&mut self, ui: &mut Ui, st: &mut Studio, r: Rect) {
        let Some((i, mut text, focus)) = self.rename.take() else { return };
        let resp = ui.put(r.shrink2(vec2(0.0, 2.0)), egui::TextEdit::singleline(&mut text).hint_text(st.prefs.pages[i].name.as_str()).char_limit(40).margin(vec2(6.0, 4.0)).vertical_align(egui::Align::Center));
        if focus { resp.request_focus() }
        if resp.lost_focus() && !focus {
            if !ui.input(|i| i.key_pressed(egui::Key::Escape)) { st.prefs.rename_page(i, &text) }
        } else { self.rename = Some((i, text, false)) }
    }
    /// The menu of a page: what it is based on, then what can be done with it.
    fn page_menu(&mut self, ui: &mut Ui, st: &Studio, i: usize) -> Option<PageAsk> {
        let mut ask = None;
        let kind = st.prefs.pages[i].kind;
        ui.horizontal(|ui| { icons::inline(ui, base_icon(kind)); ui.label(egui::RichText::new(base(kind)).size(11.5).color(theme::dim())) });
        ui.separator();
        if icons::labeled(ui, &ic::FONT_DATA, "Rename").clicked() { ask = Some(PageAsk::Rename(i)) }
        if icons::labeled(ui, &ic::DUPLICATE, "Duplicate").clicked() { ask = Some(PageAsk::Copy(i)) }
        icons::submenu(ui, &ic::ADD, "Add a page", |ui| {
            for (k, t, tip) in [(Kind::Viewport, "Based on the viewport", "The scene in the middle, to draw and animate on it"), (Kind::Compositor, "Based on the compositor", "The nodes in the middle, with their preview on the side")] {
                if icons::labeled(ui, page_icon(k), t).on_hover_text(tip).clicked() { ask = Some(PageAsk::Add(k)) }
            }
            // The first pages can always come back.
            let missing: Vec<Kind> = Kind::FIRST.into_iter().filter(|k| st.prefs.pages.iter().all(|l| l.kind != *k)).collect();
            if !missing.is_empty() { ui.separator(); }
            for k in missing { if icons::labeled(ui, page_icon(k), k.name()).on_hover_text(base(k)).clicked() { ask = Some(PageAsk::Add(k)) } }
        });
        // It stays open, to show or hide several pages in a row.
        icons::submenu(ui, &ic::RESTRICT_VIEW_OFF, "Show / hide", |ui| for (k, l) in st.prefs.pages.iter().enumerate() {
            let mut on = !l.hidden;
            let free = l.hidden || st.prefs.can_hide(k);
            if ui.add_enabled_ui(free, |ui| widgets::check(ui, &mut on, l.name.as_str())).inner.on_disabled_hover_text("One page always stays").changed() { self.ask = Some(PageAsk::Show(k, on)); ui.ctx().request_repaint() }
        });
        if let Some((_, l)) = &self.gone { if icons::labeled(ui, &ic::LOOP_BACK, &format!("Bring back {}", l.name)).clicked() { ask = Some(PageAsk::Back) } }
        ui.separator();
        ui.add_enabled_ui(st.prefs.pages.len() > 1, |ui| if icons::labeled(ui, &ic::TRASH, "Delete").on_disabled_hover_text("The last page stays").clicked() { ask = Some(PageAsk::Delete(i)) });
        ask
    }
    fn change_pages(&mut self, a: PageAsk, st: &mut Studio) {
        self.rename = None;
        self.know_tabs(st);
        match a {
            PageAsk::Go(i) => self.go(i, st),
            PageAsk::Rename(i) => self.rename = Some((i, st.prefs.pages[i].name.clone(), true)),
            PageAsk::Copy(i) => { let n = st.prefs.copy_page(i); let t = self.new_tab(self.tabs[i].x); self.tabs.insert(n, t); self.go(n, st) }
            PageAsk::Add(k) => {
                let n = st.prefs.add_page(k);
                let t = self.new_tab(f32::NAN);
                self.tabs.push(t);
                self.go(n, st);
                // A new page is named right away; left empty, it keeps the name it got.
                if !Kind::FIRST.contains(&k) { self.rename = Some((n, String::new(), true)) }
                st.status = format!("{} added. {}.", st.prefs.cur().name, base(k));
            }
            PageAsk::Delete(i) => {
                let shown = i == st.prefs.page;
                let Some(l) = st.prefs.remove_page(i) else { return };
                self.leaving.push((self.tabs.remove(i), l.name.clone(), l.kind));
                st.status = format!("{} deleted. Right-click a page to bring it back.", l.name);
                self.gone = Some((i, l));
                if shown { let n = st.prefs.page; self.go(n, st) }
            }
            PageAsk::Move(from, to) => { st.prefs.move_page(from, to); let t = self.tabs.remove(from); self.tabs.insert(to, t); if let Some(h) = &mut self.held { h.0 = to } }
            PageAsk::Show(i, on) => {
                let was = st.prefs.page;
                st.prefs.show_page(i, on);
                if st.prefs.page != was { let n = st.prefs.page; self.go(n, st) }
            }
            PageAsk::Back => if let Some((i, l)) = self.gone.take() {
                let i = i.min(st.prefs.pages.len());
                st.prefs.pages.insert(i, l);
                let t = self.new_tab(f32::NAN);
                self.tabs.insert(i, t);
                self.go(i, st);
            }
        }
    }

    /// Cards stacked in one column. Each one is a panel of its own, with its own scrolling and
    /// height; only the width is shared. Drag a title to move a card anywhere.
    fn stack(&mut self, ctx: &egui::Context, st: &mut Studio, right: bool, col: Rect) -> Option<Drop> {
        let list = st.prefs.list(right).to_vec();
        if list.is_empty() { return None }
        let first = self.cards.len();
        let zone = if right { Zone::Right } else { Zone::Left };
        let full: Vec<f32> = list.iter().map(|s| natural(ctx, st, *s)).collect();
        let open: Vec<f32> = list.iter().map(|s| ctx.animate_bool_with_time_and_easing(card_id(*s).with("reveal"), !st.prefs.folded(*s), 0.22, egui::emath::easing::quadratic_in_out)).collect();
        let want: Vec<f32> = list.iter().map(|s| st.prefs.cur().heights[*s as usize] * col.height()).collect();
        let sizes = share(col.height(), &want, &full, &open);
        let (mut act, mut size) = (None, None);
        let mut y = col.min.y;
        for (i, s) in list.iter().enumerate() {
            let r = Rect::from_min_size(pos2(col.min.x, y), vec2(col.width(), sizes[i]));
            let edge = y + sizes[i];
            let after: Vec<&Side> = list[i + 1..].iter().filter(|s| !st.prefs.folded(**s)).collect();
            y = edge + CARD_GAP;
            self.cards.push((*s, zone, r));
            float(ctx, ("card", *s), r, 0.0, |ui| {
                let head = card_title(ui, st, *s, r, zone, &mut act);
                let is_open = !st.prefs.folded(*s);
                let body = Rect::from_min_max(pos2(r.min.x + 9.0, head.max.y + 5.0), r.max - vec2(9.0, FOOT - 1.0));
                if open[i] > 0.0 && body.height() > 2.0 {
                    if s.wide() { editor(ui, st, *s, body, false) } else { let o = card_body(ui, st, *s, body); self.scrolls.insert(*s, o); }
                }
                // The inner edge of any card sets the width of the whole stack.
                let d = grip(ui, r, if right { Edge::Left } else { Edge::Right });
                if d != 0.0 { st.prefs.now().widths[right as usize] = (r.width() + if right { -d } else { d }).clamp(LIMITS[right as usize].0, LIMITS[right as usize].1) }
                // The last open card ends where the stack does.
                if is_open && !after.is_empty() {
                    let d = grip(ui, r, Edge::Bottom);
                    if d != 0.0 { size = Some((i, d)) }
                }
            });
        }
        // Resizing one card takes from, or gives to, the next open one.
        if let Some((i, d)) = size {
            let mut h = sizes.clone();
            h[i] = (sizes[i] + d).clamp(CARD_MIN, full[i].max(CARD_MIN));
            if let Some(j) = (i + 1..list.len()).find(|j| open[*j] >= 1.0) {
                h[j] = (sizes[j] - (h[i] - sizes[i])).max(CARD_MIN).min(full[j].max(CARD_MIN));
            }
            for (k, s) in list.iter().enumerate() { if open[k] >= 1.0 { st.prefs.now().heights[*s as usize] = h[k] / col.height() } }
        }
        if let Some((s, a)) = act { return apply_act(st, s, a, col) }
        if !egui::DragAndDrop::has_payload_of_type::<Side>(ctx) { return None }
        let p = ctx.input(|i| i.pointer.latest_pos())?;
        if !col.expand(6.0).contains(p) { return None }
        // Dropped above the first card whose middle lies below the pointer. Titles count as the
        // middle of tall cards, so a card lands where its title is aimed.
        let before = self.cards[first..].iter().find(|c| p.y < c.2.min.y + (c.2.height() / 2.0).min(60.0));
        let y = before.map_or(self.cards[first..].last().map_or(col.min.y, |c| c.2.max.y + 3.0), |c| c.2.min.y - 3.0).clamp(col.min.y, col.max.y);
        let top = ctx.layer_painter(egui::LayerId::new(Order::Tooltip, Id::new(("dropline", right))));
        top.rect_filled(Rect::from_center_size(pos2(col.center().x, y), vec2(col.width() - 16.0, 4.0)), 2.0, theme::select());
        if !ctx.input(|i| i.pointer.any_released()) { return None }
        let s = *egui::DragAndDrop::take_payload::<Side>(ctx)?;
        Some((s, zone, before.map(|c| c.0)))
    }
    /// Cards side by side along the bottom edge, sharing one height.
    fn bottom(&mut self, ctx: &egui::Context, st: &mut Studio, row: Rect) -> Option<Drop> {
        let list = st.prefs.docked(Zone::Bottom).to_vec();
        if list.is_empty() { return None }
        let first = self.cards.len();
        let host = host(&st.prefs);
        let room = row.width() - CARD_GAP * (list.len() - 1) as f32;
        let total: f32 = list.iter().map(|s| st.prefs.cur().spans[*s as usize]).sum();
        // A floor under every card, so none disappears; the rest is shared out.
        let floor = (room / list.len() as f32).min(150.0);
        let sizes: Vec<f32> = list.iter().map(|s| floor + (room - floor * list.len() as f32) * st.prefs.cur().spans[*s as usize] / total.max(1e-3)).collect();
        let (mut act, mut tall, mut span) = (None, 0.0, None);
        let mut x = row.min.x;
        for (i, s) in list.iter().enumerate() {
            let folded = st.prefs.folded(*s);
            let h = if folded { HEAD } else { row.height() };
            let r = Rect::from_min_max(pos2(x, row.max.y - h), pos2(x + sizes[i], row.max.y));
            x += sizes[i] + CARD_GAP;
            self.cards.push((*s, Zone::Bottom, r));
            float(ctx, ("card", *s), r, 0.0, |ui| {
                let head = card_title(ui, st, *s, r, Zone::Bottom, &mut act);
                if folded { return }
                tall += grip(ui, r, Edge::Top);
                let body = Rect::from_min_max(pos2(r.min.x + 10.0, head.max.y + 5.0), r.max - vec2(10.0, 9.0));
                if s.wide() { editor(ui, st, *s, body, host == Some(*s)) } else { let o = card_body(ui, st, *s, body); self.scrolls.insert(*s, o); }
                if i + 1 < list.len() { let d = grip(ui, r, Edge::Right); if d != 0.0 { span = Some((i, d)) } }
            });
        }
        if tall != 0.0 { st.prefs.now().bottom = (row.height() - tall).max(170.0) }
        if let Some((i, d)) = span {
            let mut w: Vec<f32> = sizes.iter().map(|s| s - floor).collect();
            let d = d.clamp(-w[i], w[i + 1]);
            (w[i], w[i + 1]) = (w[i] + d, w[i + 1] - d);
            let all: f32 = w.iter().sum::<f32>().max(1.0);
            for (s, w) in list.iter().zip(w) { st.prefs.now().spans[*s as usize] = (w / all).max(0.001) }
        }
        if let Some((s, a)) = act { return apply_act(st, s, a, row) }
        if !egui::DragAndDrop::has_payload_of_type::<Side>(ctx) { return None }
        let p = ctx.input(|i| i.pointer.latest_pos())?;
        if !row.expand(4.0).contains(p) { return None }
        let before = self.cards[first..].iter().find(|c| p.x < c.2.center().x);
        let at = before.map_or(row.max.x - 2.0, |c| c.2.min.x - 3.0).max(row.min.x);
        let top = ctx.layer_painter(egui::LayerId::new(Order::Tooltip, Id::new("dropline bottom")));
        top.rect_filled(Rect::from_center_size(pos2(at, row.center().y), vec2(4.0, row.height() - 16.0)), 2.0, theme::select());
        if !ctx.input(|i| i.pointer.any_released()) { return None }
        let s = *egui::DragAndDrop::take_payload::<Side>(ctx)?;
        Some((s, Zone::Bottom, before.map(|c| c.0)))
    }
    /// Panels in windows of their own: the title moves them, or docks them when dropped on a panel.
    fn floats(&mut self, ctx: &egui::Context, st: &mut Studio) {
        let screen = ctx.screen_rect();
        for s in st.prefs.cur().floating.iter().map(|f| f.side).collect::<Vec<_>>() {
            let Some(f) = st.prefs.now().floating.iter_mut().find(|f| f.side == s) else { continue };
            let f = &mut f.rect;
            // Always reachable, whatever happened to the window since.
            (f[2], f[3]) = (f[2].clamp(200.0, (screen.width() - 20.0).max(200.0)), f[3].clamp(120.0, (screen.height() - 20.0).max(120.0)));
            (f[0], f[1]) = (f[0].clamp(40.0 - f[2], (screen.max.x - 40.0).max(0.0)), f[1].clamp(0.0, (screen.max.y - 30.0).max(0.0)));
            // No taller than its contents: the stored height comes back when they grow.
            let (stored, f0, f1, f2) = (f[3], f[0], f[1], f[2]);
            let tall = stored.min(natural(ctx, st, s) + 4.0);
            let r = Rect::from_min_size(pos2(f0, f1), vec2(f2, tall));
            let (name, icon, color) = s.info();
            let mut close = false;
            let mut dock = None;
            let mut shift = vec2(0.0, 0.0);
            let mut grow = vec2(0.0, 0.0);
            egui::Area::new(Id::new(("window", s))).order(Order::Foreground).fixed_pos(r.min).movable(false).constrain(false).show(ctx, |ui| {
                let (q, _) = ui.allocate_exact_size(r.size(), Sense::click_and_drag());
                ui.painter().rect(q, 14.0, theme::panel(), egui::Stroke::new(1.0_f32, theme::outline()));
                let head = Rect::from_min_size(q.min, vec2(q.width(), 30.0)).shrink(2.0);
                let resp = ui.interact(head, ui.id().with(("title", s)), Sense::click_and_drag());
                title(ui, head, name, icon, color, if resp.hovered() { 0.24 } else { 0.14 }, 16.0);
                if resp.dragged() { shift = resp.drag_delta(); ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing) }
                resp.dnd_set_drag_payload(s);
                resp.context_menu(|ui| for (t, z) in [("Dock left", Zone::Left), ("Dock right", Zone::Right), ("Dock at the bottom", Zone::Bottom)] {
                    if icons::labeled(ui, &ic::AREA_DOCK, t).clicked() { dock = Some(z); ui.close_menu() }
                });
                close = close_button(ui, head, ("close", s));
                let body = Rect::from_min_max(pos2(q.min.x + 9.0, head.max.y + 5.0), q.max - vec2(9.0, 10.0));
                if s.wide() { editor(ui, st, s, body, false) } else { let o = card_body(ui, st, s, body); self.scrolls.insert(s, o); }
                let k = Rect::from_min_max(q.max - vec2(18.0, 18.0), q.max);
                let g = ui.interact(k, ui.id().with(("size", s)), Sense::drag());
                let hot = g.hovered() || g.dragged();
                for d in [5.0, 9.0] { ui.painter().line_segment([q.max - vec2(4.0, d), q.max - vec2(d, 4.0)], egui::Stroke::new(1.5_f32, if hot { theme::accent_hot() } else { theme::dim() })); }
                if hot { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNwSe) }
                if g.dragged() { grow = g.drag_delta() + vec2(0.0, tall - stored) }
            });
            if let Some(f) = st.prefs.now().floating.iter_mut().find(|f| f.side == s) { f.rect = [f.rect[0] + shift.x, f.rect[1] + shift.y, f.rect[2] + grow.x, f.rect[3] + grow.y] }
            if close { st.prefs.close(s) }
            if let Some(z) = dock { st.prefs.dock(s, z, None) }
        }
    }
    /// While a card is dragged, an empty panel shows a place to drop it.
    fn drop_on_empty(&mut self, ctx: &egui::Context, st: &Studio, p: &Plan, drop: &mut Option<Drop>) {
        if !egui::DragAndDrop::has_payload_of_type::<Side>(ctx) { return }
        let full = ctx.screen_rect();
        for zone in [Zone::Left, Zone::Right, Zone::Bottom] {
            if !st.prefs.docked(zone).is_empty() { continue }
            let h = p.free.max.y;
            let r = match zone {
                Zone::Left => Rect::from_min_max(pos2(GAP, GAP + TOP + GAP), pos2(70.0, h)),
                Zone::Right => Rect::from_min_max(pos2(full.max.x - 70.0, GAP), pos2(full.max.x - GAP, h)),
                Zone::Bottom => Rect::from_min_max(pos2(p.play.min.x + 70.0, full.max.y - 70.0), pos2(p.play.max.x.max(p.play.min.x + 200.0) - 70.0, full.max.y - GAP)),
            };
            let top = ctx.layer_painter(egui::LayerId::new(Order::Tooltip, Id::new(("droptarget", zone))));
            let over = ctx.input(|i| i.pointer.latest_pos()).is_some_and(|q| r.contains(q));
            top.rect(r, 14.0, theme::mix(theme::canvas(), theme::accent(), if over { 0.5 } else { 0.25 }), egui::Stroke::new(2.0_f32, theme::accent()));
            if over && ctx.input(|i| i.pointer.any_released()) { if let Some(s) = egui::DragAndDrop::take_payload::<Side>(ctx) { *drop = Some((*s, zone, None)) } }
        }
    }
    /// Playback on its own, when no docked editor carries it.
    fn play_bar(&mut self, ui: &mut Ui, st: &mut Studio) {
        let r = ui.available_rect_before_wrap();
        let tw = panels::TRANSPORT_W.min(r.width());
        // Centred, unless that leaves too little room for the range.
        let at = (r.center().x - tw / 2.0).min(r.max.x - 230.0 - tw).max(r.min.x);
        transport(ui, st, Rect::from_min_size(pos2(at, r.min.y), vec2(tw, 34.0)));
        range(ui, st, Rect::from_min_max(pos2((at + tw + 8.0).min(r.max.x), r.min.y), pos2(r.max.x, r.min.y + 34.0)), true);
    }

    // ------------------------------------------------------------ toolbar

    /// Tools can be dragged onto each other to reorder them; right-click customises the bar.
    fn toolbar(&mut self, ui: &mut Ui, st: &mut Studio, cols: usize) {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let (kind, labels) = (st.active_kind(), st.prefs.labels);
        let size = cell(labels);
        let o = ui.cursor().min;
        let bar = ui.clip_rect();
        ui.allocate_space(tools_size(&st.prefs.shown(), cols, labels) - vec2(PAD, PAD) * 2.0);
        let groups = st.prefs.shown();
        let mut y = o.y;
        let mut moved = None;
        for (gi, g) in groups.iter().enumerate() {
            if gi > 0 {
                ui.painter().hline(o.x + 6.0..=o.x + cols as f32 * size.x - 6.0, y + SEP / 2.0, egui::Stroke::new(1.0_f32, theme::outline()));
                y += SEP;
            }
            for (k, t) in g.iter().enumerate() {
                let r = Rect::from_min_size(pos2(o.x + (k % cols) as f32 * size.x, y + (k / cols) as f32 * size.y), size);
                let resp = ui.interact(r, ui.id().with(("tool", *t)), Sense::click_and_drag());
                let (icon, tip) = t.info();
                let (ok, on) = (t.works_on(kind), st.shown_tool() == *t);
                let q = r.shrink(1.5);
                let fill = if on { theme::accent() } else if resp.hovered() && ok { theme::hover() } else { Color32::TRANSPARENT };
                ui.painter().rect_filled(q, 9.0, fill);
                let c = if on { theme::on_accent() } else if ok { theme::text() } else { theme::off() };
                let at = if labels { pos2(q.center().x, q.min.y + 14.0) } else { q.center() };
                icons::paint(ui.painter(), at, 20.0, icon, c);
                if labels { ui.painter_at(q).text(pos2(q.center().x, q.max.y - 8.0), Align2::CENTER_CENTER, t.label(), FontId::proportional(9.5), c); }
                resp.dnd_set_drag_payload(*t);
                if resp.dnd_hover_payload::<Tool>().is_some_and(|x| *x != *t) { ui.painter().vline(r.min.x, r.y_range(), egui::Stroke::new(2.0_f32, theme::select())); }
                if let Some(x) = resp.dnd_release_payload::<Tool>() { moved = Some((*x, *t)) }
                if resp.clicked() { st.set_tool(*t) }
                resp.on_hover_text(if ok { tip.to_string() } else { format!("{tip}\nNot available on this level type") });
            }
            y += g.len().div_ceil(cols) as f32 * size.y;
        }
        if groups.is_empty() { icons::paint(ui.painter(), ui.max_rect().center(), 20.0, &ic::TOOL_SETTINGS, theme::dim()) }
        if let Some((a, b)) = moved { st.prefs.move_tool(a, b) }
        let area = bar.expand(PAD);
        if ui.rect_contains_pointer(area) && ui.input(|i| i.pointer.secondary_clicked()) { self.customize = ui.input(|i| i.pointer.interact_pos()) }
        if let (true, Some(t), Some(p)) = (ui.input(|i| i.pointer.is_decidedly_dragging()), egui::DragAndDrop::payload::<Tool>(ui.ctx()), ui.input(|i| i.pointer.latest_pos())) {
            let top = ui.ctx().layer_painter(egui::LayerId::new(Order::Tooltip, Id::new("toolghost")));
            icons::paint(&top, p, 24.0, t.info().0, theme::select());
        }
    }

    fn customize_window(&mut self, ctx: &egui::Context, st: &mut Studio) {
        let Some(at) = self.customize else { return };
        #[derive(Clone, Copy, PartialEq)]
        enum Item { Tool(Tool), Group(usize) }
        let mut open = true;
        let h = (ctx.screen_rect().height() - 160.0).clamp(160.0, 460.0);
        crate::widgets::by_top(ctx, egui::Id::new("Customize toolbar"), None);
        egui::Window::new("Customize toolbar").order(Order::Foreground).open(&mut open).collapsible(false).resizable(false)
            .default_pos(at + vec2(12.0, 0.0)).fixed_size(vec2(270.0, h)).show(ctx, |ui| {
            ui.horizontal(|ui| {
                crate::widgets::check(ui, &mut st.prefs.labels, "Show labels");
                if icons::labeled(ui, &ic::LOOP_BACK, "Reset").clicked() { st.prefs.reset_tools() }
            });
            ui.weak("Tick to show. Drag rows to reorder.");
            let mut done: Option<(Item, Item)> = None;
            egui::ScrollArea::vertical().max_height(h - 90.0).auto_shrink(false).show_list(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                // Returns whether the visibility box was clicked.
                let mut line = |ui: &mut Ui, me: Item, icon: &Icon, name: &str, vis: &mut bool, depth: f32| {
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 8.0, 26.0), Sense::click_and_drag());
                    let target = resp.dnd_hover_payload::<Item>().is_some_and(|x| *x != me);
                    ui.painter().rect_filled(r, 8.0, if resp.dragged() || resp.hovered() { theme::hover() } else if depth == 0.0 { theme::card() } else { Color32::TRANSPARENT });
                    if target { ui.painter().hline(r.x_range(), r.min.y, egui::Stroke::new(2.0_f32, theme::select())); }
                    let x = r.min.x + 12.0 + depth;
                    icons::paint(ui.painter(), pos2(x, r.center().y), 14.0, &ic::GRIP, theme::dim());
                    icons::paint(ui.painter(), pos2(x + 20.0, r.center().y), 17.0, if *vis { &ic::CHECKBOX_HLT } else { &ic::CHECKBOX_DEHLT }, if *vis { theme::text() } else { theme::dim() });
                    icons::paint(ui.painter(), pos2(x + 42.0, r.center().y), 17.0, icon, if *vis { theme::text() } else { theme::off() });
                    ui.painter_at(r).text(pos2(x + 56.0, r.center().y), Align2::LEFT_CENTER, name, FontId::proportional(12.5), if *vis { theme::text() } else { theme::dim() });
                    if resp.clicked() { *vis = !*vis }
                    resp.dnd_set_drag_payload(me);
                    if let Some(x) = resp.dnd_release_payload::<Item>() { done = Some((*x, me)) }
                };
                for (i, g) in st.prefs.groups.iter_mut().enumerate() {
                    let name = g.name.clone();
                    line(ui, Item::Group(i), &ic::TOOL_SETTINGS, &name, &mut g.visible, 0.0);
                    for (t, v) in &mut g.tools { line(ui, Item::Tool(*t), t.info().0, t.name(), v, 16.0) }
                }
            });
            match done {
                Some((Item::Tool(a), Item::Tool(b))) => st.prefs.move_tool(a, b),
                Some((Item::Tool(a), Item::Group(g))) => st.prefs.tool_to_group(a, g),
                Some((Item::Group(a), Item::Group(b))) => st.prefs.move_group(a, b),
                Some((Item::Group(a), Item::Tool(t))) => if let Some(b) = st.prefs.groups.iter().position(|g| g.tools.iter().any(|x| x.0 == t)) { st.prefs.move_group(a, b) },
                None => {}
            }
        });
        if !open { self.customize = None }
    }

    fn prefs_window(&mut self, ctx: &egui::Context, st: &mut Studio) {
        if !st.show_prefs { self.capture = None; return }
        if std::mem::take(&mut st.addons.manage) { (self.tab, self.capture) = (ADDONS, None) }
        let mut open = true;
        let h = (ctx.screen_rect().height() - 120.0).clamp(240.0, 600.0);
        widgets::by_top(ctx, Id::new("Preferences"), None);
        egui::Window::new("Preferences").order(Order::Foreground).open(&mut open).collapsible(false).resizable(false)
            .pivot(Align2::CENTER_CENTER).default_pos(ctx.screen_rect().center()).fixed_size(vec2(720.0, h)).show(ctx, |ui| {
            widgets::tabs(ui, |ui| {
                let w = (ui.available_width() - 4.0 * (TABS.len() - 1) as f32) / TABS.len() as f32;
                for (i, (name, icon)) in TABS.iter().enumerate() {
                    if widgets::tab(ui, icon, name, "", self.tab == i, Some(w.floor())).clicked() && self.tab != i { (self.tab, self.capture) = (i, None) }
                }
            });
            ui.add_space(2.0);
            let h = h - 52.0;
            if self.tab == KEYS { ui.add_space(6.0); self.keys_tab(ui, st, h - 6.0) } else {
                egui::ScrollArea::vertical().id_salt(("general", self.tab)).max_height(h).auto_shrink(false).show_list(ui, |ui| {
                    ui.set_max_width(ui.available_width() - 10.0);
                    match self.tab { 0 => self.interface_tab(ui, st), 1 => drawing_tab(ui, st), 2 => viewport_tab(ui, st), 3 => system_tab(ui, st), _ => { ui.add_space(8.0); crate::addons::page(ui, st) } }
                });
            }
        });
        if !open { st.show_prefs = false; self.capture = None }
    }
    /// The addons are on screen: their files are watched.
    pub fn on_addons(&self, st: &Studio) -> bool { st.show_prefs && self.tab == ADDONS }
    #[cfg(test)]
    pub fn show_tab(&mut self, i: usize) { self.tab = i }
    fn interface_tab(&mut self, ui: &mut Ui, st: &mut Studio) {
        let zoom = ui.ctx().zoom_factor();
        widgets::group(ui, "Appearance", |ui| {
            widgets::row(ui, "Theme", None, |ui| widgets::choose(ui, &mut st.prefs.theme, &theme::Theme::ALL.map(|t| (t, match t { theme::Theme::Dark => "Dark", theme::Theme::Light => "Light", theme::Theme::Darker => "Darker" }, ""))));
            // The scale is applied on release: the slider would run away from the pointer otherwise.
            let mut v = self.scale_edit.unwrap_or(st.prefs.scale) * 100.0;
            if widgets::slider(ui, "Interface scale (%)", &mut v, 60.0..=200.0) { self.scale_edit = Some(v.round() / 100.0) }
            if !ui.input(|i| i.pointer.any_down()) { if let Some(s) = self.scale_edit.take() { st.prefs.scale = s.clamp(0.6, 2.0) } }
            widgets::row(ui, "Usual scales", None, |ui| {
                let mut p = (st.prefs.scale * 100.0).round() as i32;
                if widgets::choose(ui, &mut p, &[(75, "75%", ""), (90, "90%", ""), (100, "100%", ""), (110, "110%", ""), (125, "125%", ""), (150, "150%", "")]) { st.prefs.scale = p as f32 / 100.0 }
            });
            if zoom + 0.01 < st.prefs.scale { widgets::note(ui, &format!("{:.0}% at most in this window: the panels would not fit past that.", zoom * 100.0)); }
            widgets::row(ui, "Accent color", None, |ui| {
                if icons::btn(ui, &ic::LOOP_BACK, "Default").clicked() { st.prefs.accent = theme::DEFAULT_ACCENT }
                crate::color_picker::button(ui, "accent", &mut st.prefs.accent);
                ui.add_space(6.0);
                ui.spacing_mut().item_spacing.x = 2.0;
                for c in [[0xb4, 0x50, 0x74], [0x84, 0x60, 0xb4], [0x5c, 0x8f, 0x48], theme::DEFAULT_ACCENT, [0x47, 0x72, 0xb3], [0xb0, 0x6a, 0x32], [0x7a, 0x7a, 0x7a]] {
                    let (r, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                    ui.painter().circle(r.center(), 9.0, theme::rgb(c), egui::Stroke::new(2.0_f32, if st.prefs.accent == c { theme::strong() } else { theme::card() }));
                    if resp.clicked() { st.prefs.accent = c }
                }
            });
        });
        let page = st.prefs.cur().name.clone();
        widgets::group(ui, "Panels", |ui| {
            widgets::note(ui, &format!("The panels shown on the {page} page. Each page keeps its own."));
            ui.columns(3, |c| for (i, s) in Side::ALL.into_iter().enumerate() {
                let ui = &mut c[i % 3];
                let (name, icon, color) = s.info();
                ui.horizontal(|ui| {
                    let mut on = st.prefs.place(s) != crate::prefs::Place::Closed;
                    let hit = widgets::check(ui, &mut on, "").changed();
                    let (r, _) = ui.allocate_exact_size(vec2(17.0, 17.0), Sense::hover());
                    icons::paint(ui.painter(), r.center(), 17.0, icon, color);
                    // The name is part of the box.
                    if ui.add(egui::Label::new(name).sense(Sense::click())).clicked() || hit { toggle_panel(st, s) }
                });
            });
            if icons::labeled(ui, &ic::LOOP_BACK, "Default panels").on_hover_text("The panels of every page, back where they were at first").clicked() { st.prefs.reset_layout() }
        });
        widgets::group(ui, "Toolbar", |ui| {
            widgets::check(ui, &mut st.prefs.labels, "Show tool names");
            widgets::slider_int(ui, "Columns (0 = automatic)", &mut st.prefs.cols, 0..=8);
            widgets::row(ui, "Tools shown and their order", None, |ui| if icons::labeled(ui, &ic::OPTIONS, "Customize…").clicked() { self.customize = Some(pos2(120.0, 120.0)) });
        });
    }
    fn keys_tab(&mut self, ui: &mut Ui, st: &mut Studio, h: f32) {
        use crate::shortcuts as sc;
        let defs = sc::all();
        if let Some(d) = self.capture.as_ref().and_then(|c| defs.iter().find(|d| d.id == *c)) {
            if let Some(b) = sc::capture(ui.ctx()) {
                if let Some(b) = b {
                    st.status = match st.prefs.keys.set(d, Some(b)) {
                        Some(o) => format!("{} is now {}. {o} has no shortcut any more.", d.name, b.label()),
                        None => format!("{} is now {}.", d.name, b.label()),
                    };
                }
                self.capture = None;
            }
        }
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.filter).margin(vec2(8.0, 4.0)).hint_text("Search commands or keys").desired_width(250.0));
            if icons::labeled(ui, &ic::LOOP_BACK, "Reset all").clicked() { st.prefs.keys.clear() }
        });
        ui.weak("Click a shortcut, then press the new keys. Esc cancels.");
        let q = self.filter.to_lowercase();
        egui::ScrollArea::vertical().id_salt("keys").max_height(h - 62.0).auto_shrink(false).show_list(ui, |ui| {
            ui.set_max_width(ui.available_width() - 8.0);
            for group in ["Playback", "Layers and drawings", "Tools", "View", "File and edit"] {
                let list: Vec<&sc::Def> = defs.iter().filter(|d| d.group == group).filter(|d| {
                    d.name.to_lowercase().contains(&q) || st.prefs.keys.get(d).is_some_and(|b| b.text().to_lowercase().contains(&q))
                }).collect();
                if list.is_empty() { continue }
                widgets::section(ui, &ic::KEYFRAME_HLT, group, |ui| for d in list {
                    ui.push_id(&d.id, |ui| widgets::row(ui, &d.name, None, |ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        if icons::btn(ui, &ic::X, "No shortcut").clicked() { st.prefs.keys.set(d, None); }
                        ui.add_enabled_ui(st.prefs.keys.custom(d), |ui| if icons::btn(ui, &ic::LOOP_BACK, "Default").clicked() {
                            if let Some(o) = st.prefs.keys.reset(d) { st.status = format!("{o} has no shortcut any more.") }
                        });
                        let wait = self.capture.as_deref() == Some(&d.id);
                        let t = if wait { "Press keys…".into() } else { st.prefs.keys.get(d).map_or("None".into(), |b| b.label()) };
                        let b = egui::Button::new(t).min_size(vec2(150.0, 22.0)).fill(if wait { theme::accent() } else { theme::widget() });
                        if ui.add(b).clicked() { self.capture = if wait { None } else { Some(d.id.clone()) } }
                    }));
                });
            }
        });
    }

    fn toast(&mut self, ctx: &egui::Context, st: &Studio, p: &Plan) {
        let now = ctx.input(|i| i.time);
        if self.toast.0 != st.status { self.toast = (st.status.clone(), now) }
        let left = 4.0 - (now - self.toast.1);
        if self.toast.0.is_empty() || left <= 0.0 { return }
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
        let w = (self.toast.0.chars().count() as f32 * 7.2 + 36.0).min(p.free.width().max(160.0));
        let r = Rect::from_min_size(pos2(p.free.center().x - w / 2.0, p.free.min.y), vec2(w, 32.0));
        let text = self.toast.0.clone();
        egui::Area::new(Id::new("toast")).order(Order::Foreground).fixed_pos(r.min).interactable(false).constrain(false).show(ctx, |ui| {
            let (q, _) = ui.allocate_exact_size(r.size(), Sense::hover());
            card(ui, q);
            let g = ui.painter().layout(text, FontId::proportional(12.5), theme::text(), w - 20.0);
            ui.painter().with_clip_rect(q).galley(q.center() - g.size() / 2.0, g, theme::text());
        });
    }
}

/// New layers, onion skin and brushes.
fn drawing_tab(ui: &mut Ui, st: &mut Studio) {
    widgets::group(ui, "New layers", |ui| {
        let new = widgets::row(ui, "Default layer type", None, |ui| widgets::choose(ui, &mut st.prefs.layer_kind, &crate::model::LevelKind::ALL.map(|k| (k, k.name(), k.about())))).0;
        // A document still empty takes it at once.
        if new && st.untouched() { let p = st.project.clone(); st.begin(p) }
        widgets::note(ui, "Used by New layer (Alt N) and by the first layer, at launch and in a new document. The other types stay one click away in the Level menu.");
        widgets::check(ui, &mut st.prefs.onion_new_layers, "Onion skin on from the start")
            .on_hover_text("New layers, and the layers of a new document, start with their onion skin on. Each layer can still be switched in the timeline.");
        if widgets::check(ui, &mut st.prefs.create_in_hold, "New scenes: drawing on a held frame creates a new drawing")
            .on_hover_text("The default of new scenes. Each scene keeps its own choice (the key button in the timeline), saved in its file. An empty frame always gets a new drawing.")
            .changed() && st.untouched() { st.create_in_hold = st.prefs.create_in_hold }
    });
    widgets::group(ui, "Animation", |ui| {
        widgets::check(ui, &mut st.prefs.auto_key, "Add keyframes automatically");
        widgets::note(ui, "When this is off, changing a value never adds a keyframe: right click it, then Insert keyframe. The round button beside the playback controls switches it too.");
        widgets::check(ui, &mut st.prefs.scrub_sound, "Play the sound when changing frame");
        widgets::note(ui, "Each frame you move to is heard, with the arrows or by dragging the playhead. Muted sounds stay silent.");
    });
    widgets::group(ui, "Color panel", |ui| {
        widgets::row(ui, "Tools shown", None, |ui| widgets::choose(ui, &mut st.prefs.color_advanced, &[
            (false, "Simple", "The wheel and the opacity"),
            (true, "Advanced", "Adds sliders and numbers for HSV or RGB"),
        ]));
        widgets::check(ui, &mut st.prefs.color_reference, "Reference picture").on_hover_text("A place in the Color panel for a picture to take colors from");
    });
    widgets::group(ui, "Onion skin colors", |ui| {
        let before = st.prefs.onion_tints;
        widgets::row(ui, "Drawings before", None, |ui| { crate::color_picker::button(ui, "pref-onion-before", &mut st.prefs.onion_tints[0]); });
        widgets::row(ui, "Drawings after", None, |ui| { crate::color_picker::button(ui, "pref-onion-after", &mut st.prefs.onion_tints[1]); });
        ui.add_enabled_ui(st.prefs.onion_tints != crate::prefs::ONION_TINTS, |ui| if icons::labeled(ui, &ic::LOOP_BACK, "Default colors").clicked() { st.prefs.onion_tints = crate::prefs::ONION_TINTS });
        if st.prefs.onion_tints != before { st.view.tex.tints = st.prefs.onion_tints }
    });
    crate::pegs::preferences(ui, st);
    widgets::group(ui, "Brushes", |ui| {
        widgets::row(ui, "Procreate .brush and .brushset, Photoshop .abr", None, |ui| if icons::labeled(ui, &ic::IMPORT, "Import brushes…").clicked() { brush_panel::import_dialog(st) });
        widgets::note(ui, "Files can also be dropped on the window.");
        brush_panel::report(ui, st);
    });
}
/// What the viewport shows, and how fast it moves.
fn viewport_tab(ui: &mut Ui, st: &mut Studio) {
    widgets::group(ui, "Effects on screen", |ui| {
        use crate::prefs::FxOpen;
        let new = widgets::row(ui, "When a scene opens", None, |ui| widgets::choose(ui, &mut st.prefs.fx_open, &[
            (FxOpen::AsLeft, "As left", "Each scene opens as it was saved; a new one keeps what is on screen"),
            (FxOpen::Shown, "Shown", "Every scene opens with its effects shown"), (FxOpen::Hidden, "Hidden", "Every scene opens with its effects hidden"),
        ])).0;
        if new && st.untouched() { st.default_fx() }
        widgets::note(ui, "Exports always have every effect. Shift E shows or hides them at any time.");
        ui.add_enabled_ui(crate::gpu_view::ready(), |ui| widgets::check(ui, &mut st.prefs.quick_mix, "Always show masks"));
        widgets::note(ui, "Masks and opacity stay on screen even while effects are hidden.");
        ui.add_enabled_ui(crate::gpu_view::ready() && st.prefs.quick_mix, |ui| widgets::check(ui, &mut st.prefs.quick_blends, "Always show blend modes"));
        widgets::note(ui, "Off, blend modes show with the effects only.");
    });
    widgets::group(ui, "Zoom and pan speed", |ui| {
        let pct = |ui: &mut Ui, label: &str, v: &mut f32, tip: &str| {
            let mut p = *v * 100.0;
            ui.scope(|ui| if widgets::slider(ui, label, &mut p, 10.0..=400.0) { *v = (p / 100.0).clamp(0.1, 4.0) });
            widgets::note(ui, tip);
        };
        widgets::check(ui, &mut st.prefs.trackpad, "Two fingers on a trackpad move the view");
        widgets::note(ui, "Pinch to zoom, turn them (or hold Alt) to turn the canvas. Off: two fingers zoom, like a mouse wheel.");
        pct(ui, "Viewer, compositor and timeline zoom (%)", &mut st.prefs.zoom_speed, "Wheel, pinch, and Ctrl + middle drag. In the Timeline, Ctrl + middle drag only.");
        pct(ui, "Graph zoom, frames (%)", &mut st.prefs.graph_zoom[0], "Ctrl + middle drag sideways in the Graph Editor.");
        pct(ui, "Graph zoom, values (%)", &mut st.prefs.graph_zoom[1], "Ctrl + middle drag up and down in the Graph Editor.");
        pct(ui, "Timeline pan (%)", &mut st.prefs.timeline_pan, "Middle drag in the Timeline and the Xsheet.");
        if icons::labeled(ui, &ic::LOOP_BACK, "Default speeds").clicked() { (st.prefs.zoom_speed, st.prefs.graph_zoom, st.prefs.timeline_pan) = (1.0, [1.0, 1.0], 1.0) }
    });
}
/// What depends on the computer: graphics card, tablet, scene files.
fn system_tab(ui: &mut Ui, st: &mut Studio) {
    widgets::group(ui, "Autosave", |ui| {
        widgets::check(ui, &mut st.prefs.autosave, "Keep a copy of unsaved work");
        ui.add_enabled_ui(st.prefs.autosave, |ui| widgets::row(ui, "Minutes between copies", None, |ui| {
            let names = crate::autosave::MINUTES.map(|m| (m, m.to_string()));
            widgets::choose(ui, &mut st.prefs.autosave_minutes, &names.each_ref().map(|(m, n)| (*m, n.as_str(), "")))
        }));
        widgets::note(ui, "If AniNim closes unexpectedly, it offers the copy at the next launch. Your own file only changes when you save it.");
        if let Some(t) = st.auto.last { widgets::note(ui, &format!("Last copy of this scene: {}", crate::dialogs::when(t))); }
    });
    widgets::group(ui, "Performance", |ui| {
        let card = crate::gpu_fx::available();
        widgets::row(ui, "Work effects out on", None, |ui| ui.add_enabled_ui(card, |ui| {
            let mut gpu = card && st.prefs.gpu_effects;
            if widgets::choose(ui, &mut gpu, &[(true, "Graphics card", ""), (false, "Processor", "")]) { st.prefs.gpu_effects = gpu }
        }));
        crate::gpu_fx::set_enabled(st.prefs.gpu_effects);
        widgets::note(ui, if card { "The graphics card works blurs, glows and colour effects out many times faster. Both give the same picture." } else { "No graphics card the effects can use here: they are worked out on the processor." });
    });
    if !cfg!(windows) {
        widgets::group(ui, "Pen tablet", |ui| {
            widgets::check(ui, &mut st.prefs.wintab, "Read pen pressure");
            widgets::note(ui, "From any tablet whose driver tells it to the system. Without it, the pen draws like a mouse.");
            if st.prefs.wintab { widgets::note(ui, if st.view.wintab_found { "The pen tells its pressure." } else { "No pen seen yet: move it over the tablet." }); }
        });
        return;
    }
    widgets::group(ui, "Pen tablet", |ui| {
        widgets::check(ui, &mut st.prefs.wintab, "Read pen pressure through Wintab");
        widgets::note(ui, "For tablets whose driver has Windows Ink turned off (Wacom, Huion, XP-Pen…). Windows Ink pressure is used first when the pen sends it.");
        if st.prefs.wintab { widgets::note(ui, if st.view.wintab_found { "Wintab tablet found." } else { "No Wintab tablet driver found." }); }
    });
    widgets::group(ui, "Scene files", |ui| {
        if widgets::check(ui, &mut st.prefs.associate, "Open .anm scenes with AniNim").changed() {
            if st.prefs.associate { if let Err(e) = crate::assoc::register() { st.status = format!("Scene files not associated: {e}") } } else { crate::assoc::unregister() }
        }
        widgets::note(ui, "Double click and file icon, for your Windows account only. Unticking takes it back.");
    });
}
/// Open a closed panel in its usual place, or close it.
fn toggle_panel(st: &mut Studio, s: Side) {
    if st.prefs.place(s) == crate::prefs::Place::Closed { st.prefs.open(s) } else { st.prefs.close(s) }
}
/// The opacities of the onion skin alone, in a small window over the canvas, opened from the strip
/// of the timeline. The whole settings are a panel.
fn onion_window(ctx: &egui::Context, st: &mut Studio) {
    let Some(at) = st.sheet.onion_open else { return };
    let mut open = true;
    // Above the playback controls.
    let pos = pos2((at.x - 180.0).max(GAP), (at.y - 300.0).max(GAP));
    let frame = egui::Frame::none().fill(theme::panel()).rounding(18.0).stroke(egui::Stroke::new(1.0_f32, theme::edge())).inner_margin(egui::Margin::symmetric(16.0, 12.0));
    // No title: it moves by its top, above the curve, where a small bar shows it.
    const HEAD: f32 = 28.0;
    crate::widgets::by_top(ctx, Id::new("onion window"), Some(HEAD));
    egui::Window::new("Onion skin").id(Id::new("onion window")).order(Order::Foreground).title_bar(false).frame(frame).resizable(false).default_pos(pos).show(ctx, |ui| {
        ui.set_width(328.0);
        let r = ui.max_rect();
        let top = Rect::from_min_size(r.min - vec2(16.0, 12.0), vec2(r.width() + 32.0, HEAD));
        let held = ctx.is_being_dragged(Id::new("onion window").with("move"));
        let hot = held || ctx.rect_contains_pointer(ui.layer_id(), top) && !ctx.input(|i| i.pointer.any_down());
        ctx.layer_painter(ui.layer_id()).rect_filled(Rect::from_center_size(pos2(top.center().x, top.min.y + 6.5), vec2(44.0, 3.0)), 1.5, if hot { theme::accent() } else { theme::outline() });
        panels::onion_graph(ui, &mut st.view);
        let b = Rect::from_min_size(pos2(r.max.x - 20.0, r.min.y), vec2(20.0, 20.0));
        let resp = ui.interact(b, ui.id().with("close"), Sense::click()).on_hover_text("Close");
        icons::paint(ui.painter(), b.center(), 13.0, &ic::X, if resp.hovered() { theme::strong() } else { theme::dim() });
        open = !resp.clicked();
    });
    if !open { st.sheet.onion_open = None }
}

/// A panel dropped somewhere: which, in which zone, before which other.
type Drop = (Side, Zone, Option<Side>);
/// What was asked from a card's title.
#[derive(Clone, Copy)]
enum Act { Dock(Zone), Float, Close }
/// Title of a docked card, with its menu. Returns its rectangle.
fn card_title(ui: &mut Ui, st: &mut Studio, s: Side, r: Rect, zone: Zone, act: &mut Option<(Side, Act)>) -> Rect {
    let (name, icon, color) = s.info();
    let head = Rect::from_min_size(r.min, vec2(r.width(), HEAD));
    let resp = ui.interact(head, ui.id().with("title"), Sense::click_and_drag());
    let (held, is_open) = (resp.dragged(), !st.prefs.folded(s));
    title(ui, head, name, icon, color, if held { 0.4 } else if resp.hovered() { 0.24 } else { 0.14 }, 34.0);
    widgets::triangle(ui.painter(), head.left_center() + vec2(14.0, 0.0), card_id(s), is_open, theme::soft());
    icons::paint(ui.painter(), head.right_center() - vec2(36.0, 0.0), 14.0, &ic::GRIP, theme::dim());
    if close_button(ui, head, "close") { *act = Some((s, Act::Close)) }
    if resp.clicked() { st.prefs.fold(s) }
    resp.dnd_set_drag_payload(s);
    if held { ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing) }
    resp.context_menu(|ui| {
        for (z, t) in [(Zone::Left, "Dock left"), (Zone::Right, "Dock right"), (Zone::Bottom, "Dock at the bottom")] {
            if z != zone && icons::labeled(ui, &ic::AREA_DOCK, t).clicked() { *act = Some((s, Act::Dock(z))); ui.close_menu() }
        }
        if icons::labeled(ui, &ic::WINDOW, "Float").clicked() { *act = Some((s, Act::Float)); ui.close_menu() }
        if icons::labeled(ui, &ic::X, "Close").clicked() { *act = Some((s, Act::Close)); ui.close_menu() }
        if icons::labeled(ui, &ic::TRIA_UP, if is_open { "Fold" } else { "Unfold" }).clicked() { st.prefs.fold(s); ui.close_menu() }
    });
    if !ui.ctx().is_being_dragged(resp.id) { resp.on_hover_text("Click to fold. Drag to move, or right-click."); }
    head
}
fn apply_act(st: &mut Studio, s: Side, a: Act, from: Rect) -> Option<Drop> {
    match a {
        Act::Dock(z) => return Some((s, z, None)),
        Act::Close => st.prefs.close(s),
        Act::Float => {
            let x = if from.min.x < 60.0 { from.min.x + 340.0 } else { (from.min.x - 300.0).max(40.0) };
            st.prefs.float(s, x, (from.min.y - 300.0).max(70.0));
        }
    }
    None
}
/// One line of tools scrolling sideways when it does not fit.
fn strip(ui: &mut Ui, id: &str, z: Rect, f: &mut dyn FnMut(&mut Ui)) {
    if z.width() < 4.0 { return }
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(z).id_salt(id));
    c.set_clip_rect(z.intersect(ui.clip_rect()));
    egui::ScrollArea::horizontal().id_salt(id).auto_shrink(false).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show_list(&mut c, |ui| {
        ui.horizontal_centered(|ui| { ui.spacing_mut().item_spacing.x = 4.0; f(ui) });
    });
}
fn transport(ui: &mut Ui, st: &mut Studio, z: Rect) {
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(z.translate(vec2(0.0, 3.0))).id_salt("transport"));
    c.set_clip_rect(z.expand2(vec2(0.0, 4.0)).intersect(ui.clip_rect()));
    panels::transport(&mut c, st);
}
fn range(ui: &mut Ui, st: &mut Studio, z: Rect, zoom: bool) {
    if z.width() < 4.0 { return }
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(z).id_salt("range").layout(egui::Layout::right_to_left(egui::Align::Center)));
    c.set_clip_rect(z.intersect(ui.clip_rect()));
    panels::range(&mut c, st, zoom);
}
/// Timeline, Xsheet or Graph Editor, in whatever room it has. The one carrying the playback
/// controls puts them in the middle of its tools, or on a line of their own when it is narrow.
fn editor(ui: &mut Ui, st: &mut Studio, s: Side, r: Rect, plays: bool) {
    let whole = ui.clip_rect();
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt(("editor", s)));
    c.set_clip_rect(r.expand2(vec2(2.0, 0.0)).intersect(ui.clip_rect()));
    let ui = &mut c;
    if s == Side::Xsheet {
        // The tools stand in a column on the left, and go on in another when it is too short:
        // everything stays visible.
        let id = Id::new("xsheet tools width");
        let w: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(timeline::TOOLS);
        let bar = Rect::from_min_size(r.min, vec2(w, r.height()));
        // One column to begin with, whatever `w` is, or each would be as wide as all of them.
        // A pixel down, for the outline of the first button to be level with the top of the sheet.
        let first = Rect::from_min_size(pos2(r.min.x, r.min.y + 1.0), vec2(timeline::TOOLS, r.height() - 1.0));
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(first).id_salt("xtools").layout(egui::Layout::top_down(egui::Align::Center).with_main_wrap(true)));
        // Room for the outline of the button at the very top.
        c.set_clip_rect(bar.expand(2.0).intersect(whole));
        c.spacing_mut().item_spacing = vec2(4.0, 7.0);
        c.spacing_mut().button_padding = vec2(4.0, 3.0);
        timeline::add_layer_button(&mut c, st);
        timeline::tool_rule(&mut c);
        timeline::header(&mut c, st);
        // Whole columns: the tools are narrower than theirs.
        let step = timeline::TOOLS + 4.0;
        let used = ((c.min_rect().max.x - r.min.x) / step).ceil().max(1.0) * step - 4.0;
        if (used - w).abs() > 0.5 { ui.data_mut(|d| d.insert_temp(id, used)); ui.ctx().request_repaint() }
        return body(ui, Rect::from_min_max(pos2(r.min.x + w + 10.0, r.min.y), r.max), |ui| timeline::xsheet(ui, st));
    }
    let e = if s == Side::Graph { Editor::Graph } else { Editor::Timeline };
    let h = 34.0;
    let zone = |x0: f32, x1: f32, row: usize| Rect::from_min_max(pos2(x0, r.min.y + row as f32 * h), pos2(x1.max(x0), r.min.y + row as f32 * h + h));
    let tw = panels::TRANSPORT_W.min(r.width());
    let mut tools = |ui: &mut Ui, z: Rect| strip(ui, "edit", z, &mut |ui| match e { Editor::Graph => curve_editor::header(ui, st), _ => timeline::header(ui, st) });
    let rows = if !plays { tools(ui, zone(r.min.x, r.max.x - if e == Editor::Graph { 0.0 } else { 66.0 }, 0)); 1 }
        else if r.width() > tw + 420.0 {
            let side = (r.width() - tw) / 2.0 - 8.0;
            tools(ui, zone(r.min.x, r.min.x + side, 0));
            transport(ui, st, zone(r.center().x - tw / 2.0, r.center().x + tw / 2.0, 0));
            range(ui, st, zone(r.max.x - side, r.max.x, 0), e != Editor::Graph);
            1
        } else {
            tools(ui, zone(r.min.x, r.max.x - 246.0, 0));
            range(ui, st, zone((r.max.x - 240.0).max(r.min.x), r.max.x, 0), e != Editor::Graph);
            transport(ui, st, zone(r.center().x - tw / 2.0, r.center().x + tw / 2.0, 1));
            2
        };
    if !plays && e == Editor::Timeline {
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(zone((r.max.x - 62.0).max(r.min.x), r.max.x, 0)).id_salt("zoom").layout(egui::Layout::right_to_left(egui::Align::Center)));
        panels::zoom(&mut c, st);
    }
    body(ui, Rect::from_min_max(pos2(r.min.x, r.min.y + rows as f32 * h + 6.0), r.max), |ui| content(ui, e, st));
}
fn body(ui: &mut Ui, r: Rect, f: impl FnOnce(&mut Ui)) {
    if r.height() < 8.0 || r.width() < 8.0 { return }
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt("content"));
    c.set_clip_rect(r.intersect(ui.clip_rect()));
    f(&mut c);
}

/// Gap between the cards of a stack, height of a title, and margin under the contents.
const CARD_GAP: f32 = 8.0;
const HEAD: f32 = 32.0;
const FOOT: f32 = 12.0;
const CARD_MIN: f32 = 110.0;
fn card_id(s: Side) -> Id { Id::new(("card state", s)) }

/// Height of a card showing all its contents, from what was drawn last.
fn natural(ctx: &egui::Context, st: &Studio, s: Side) -> f32 {
    HEAD + 5.0 + FOOT + match s {
        // These two hold a list that scrolls by itself.
        Side::Brushes | Side::Timeline | Side::Xsheet | Side::Graph => 4000.0,
        Side::Stage => 44.0 + st.project.objects.len() as f32 * 27.0 + 30.0,
        _ => ctx.data(|d| d.get_temp(card_id(s).with("height"))).unwrap_or(4000.0),
    }
}
/// Heights of a stack's cards, which fill it from top to bottom: what each one wants, shrunk
/// together when they do not all fit. Room left over goes to the cards with more to show, then to
/// the last open one. `open` goes from 0 (only the title) to 1: a stack all folded is titles only.
fn share(room: f32, want: &[f32], full: &[f32], open: &[f32]) -> Vec<f32> {
    let gaps = CARD_GAP * want.len().saturating_sub(1) as f32;
    let mut body: Vec<f32> = (0..want.len()).map(|i| ((want[i].max(CARD_MIN).min(full[i]) - HEAD).max(0.0)) * open[i]).collect();
    let left = (room - gaps - HEAD * want.len() as f32).max(0.0);
    let total: f32 = body.iter().sum();
    if total <= left {
        let mut spare = left - total;
        let hidden: Vec<f32> = (0..want.len()).map(|i| ((full[i] - HEAD).max(0.0) * open[i] - body[i]).max(0.0)).collect();
        let k = (spare / hidden.iter().sum::<f32>().max(1e-3)).min(1.0);
        for (b, h) in body.iter_mut().zip(&hidden) { *b += h * k; spare -= h * k }
        // By how open each card is, so that nothing jumps while the last one folds.
        for i in (0..body.len()).rev() { let d = spare.max(0.0) * open[i]; body[i] += d; spare -= d }
        return body.iter().map(|b| b + HEAD).collect();
    }
    // Small cards keep their size as long as possible: only the excess over a common minimum shrinks.
    let min = (CARD_MIN - HEAD).min(left / body.iter().filter(|b| **b > 0.0).count().max(1) as f32);
    let low: f32 = body.iter().map(|b| b.min(min)).sum();
    let k = (left - low).max(0.0) / (total - low).max(1e-3);
    body.iter().map(|b| b.min(min) + (b - b.min(min)) * k + HEAD).collect()
}
/// Title bar of a card or window.
fn title(ui: &Ui, head: Rect, name: &str, icon: &Icon, color: Color32, tint: f32, x: f32) {
    // Neutral: only the icon carries the panel's colour.
    let k = ((tint - 0.14) / 0.26).clamp(0.0, 1.0);
    ui.painter().rect_filled(head.shrink(2.0), 12.0, if k >= 0.99 { theme::mix(theme::hover(), theme::accent(), 0.25) } else { theme::mix(theme::card(), theme::hover(), k) });
    icons::paint(ui.painter(), head.left_center() + vec2(x, 0.0), 17.0, icon, color);
    ui.painter_at(head).text(head.left_center() + vec2(x + 15.0, 0.0), Align2::LEFT_CENTER, name, FontId::proportional(13.0), theme::strong());
}
/// Contents of one card, scrolling on their own. Returns how far they are scrolled.
fn card_body(ui: &mut Ui, st: &mut Studio, s: Side, body: Rect) -> f32 {
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt(("body", s)));
    c.set_clip_rect(body.expand2(vec2(2.0, 0.0)).intersect(ui.clip_rect()));
    c.spacing_mut().item_spacing.y = 5.0;
    match s {
        // The rail of the families is painted up to the edges of the card.
        Side::Brushes => { c.set_clip_rect(Rect::from_min_max(body.min - vec2(9.0, 5.0), body.max + vec2(9.0, 9.0)).intersect(ui.clip_rect())); st.as_shown(|st| brush_panel::ui(&mut c, st)); 0.0 }
        Side::Stage => { c.horizontal(|ui| panels::outliner_header(ui, st)); panels::outliner(&mut c, st); 0.0 }
        _ => {
            let out = egui::ScrollArea::vertical().id_salt(("scroll", s)).auto_shrink(false).show_list(&mut c, |ui| {
                ui.set_max_width((ui.available_width() - 7.0).max(40.0));
                let y = ui.cursor().min.y;
                match s {
                    Side::Color => panels::color(ui, st),
                    Side::Scene => panels::scene_panel(ui, st),
                    Side::Curve => curve_editor::side(ui, st),
                    Side::Node => node_editor::side(ui, st),
                    Side::Onion => panels::onion_panel(ui, st),
                    _ => panels::properties(ui, st),
                }
                ui.min_rect().max.y - y
            });
            let id = card_id(s).with("height");
            let old: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(-1.0);
            if (old - out.inner).abs() > 0.5 { ui.data_mut(|d| d.insert_temp(id, out.inner)); ui.ctx().request_repaint() }
            out.state.offset.y
        }
    }
}

/// In the compositor the finished picture lives in a rounded overlay. Its left and bottom edges
/// and its corner resize it; the wheel, a pinch or Ctrl + drag go closer, a drag moves about, and
/// a double click shows it whole again.
fn preview(ctx: &egui::Context, st: &mut Studio, p: &Plan) {
    let size = preview_size(st, p);
    let r = Rect::from_min_size(pos2(p.free.max.x - size.x, p.free.min.y), size);
    let mut width = None;
    egui::Area::new(Id::new("preview")).order(Order::Middle).fixed_pos(r.min).movable(false).constrain(false).show(ctx, |ui| {
        let (q, resp) = ui.allocate_exact_size(r.size(), Sense::click_and_drag());
        let round = 16.0_f32.min(size.y / 4.0);
        let b = st.project.background;
        if b[3] < 255 {
            canvas::chequer(ui.painter(), &[q.left_top(), q.right_top(), q.right_bottom(), q.left_bottom()]);
            // Its corners stay round.
            for (c, d) in [(q.left_top(), vec2(1.0, 1.0)), (q.right_top(), vec2(-1.0, 1.0)), (q.right_bottom(), vec2(-1.0, -1.0)), (q.left_bottom(), vec2(1.0, -1.0))] { timeline::notch(ui.painter(), c, d, round, theme::canvas()) }
        }
        ui.painter().rect_filled(q, round, Color32::from_rgba_unmultiplied(b[0], b[1], b[2], b[3]));
        // Steps, so resizing does not render the scene again at every pixel.
        let px = size.x * st.nodes.close.0 * ctx.pixels_per_point() / st.project.width as f32;
        let scale = if px > 0.5 && !st.playing { 1.0 } else if px > 0.25 { 0.5 } else { 0.25 };
        // A blend mode pointed at in a list shows here too.
        let tried = crate::canvas::blend_tried(ctx).map(|t| crate::canvas::with_blend(&st.project, t));
        if let Some((t, _)) = st.view.fxp.get(ctx, tried.as_ref().unwrap_or(&st.project), st.frame, scale, true, false, 0.0) {
            let (k, c) = st.nodes.close;
            egui::Image::from_texture((t.id(), q.size())).uv(Rect::from_center_size(c, vec2(1.0, 1.0) / k)).rounding(round).paint_at(ui, q);
        }
        if resp.double_clicked() { st.nodes.close = (1.0, pos2(0.5, 0.5)) }
        if resp.dragged() {
            let (d, ctrl) = (resp.drag_delta(), ui.input(|i| i.modifiers.command));
            if ctrl {
                // About the point where the drag began, as in the viewer.
                let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(q.center());
                closer(&mut st.nodes.close, canvas::zoom_drag(d, st.prefs.zoom_speed), ((from - q.min) / q.size()).to_pos2());
            } else {
                let (k, c) = st.nodes.close;
                st.nodes.close.1 = within(k, c - d / q.size() / k);
                if k > 1.0 { ctx.set_cursor_icon(egui::CursorIcon::Grabbing) }
            }
        }
        // How close, shown only when the picture is not whole; a click shows it whole.
        if st.nodes.close.0 > 1.005 {
            let g = ui.painter().layout_no_wrap(format!("{:.0}%", st.nodes.close.0 * 100.0), FontId::proportional(12.0), Color32::WHITE);
            let b = Rect::from_min_size(q.right_bottom() - g.size() - vec2(24.0, 18.0), g.size() + vec2(14.0, 8.0));
            let r = ui.interact(b, ui.id().with("whole"), Sense::click()).on_hover_text("Show the whole picture");
            ui.painter().rect_filled(b, 8.0, Color32::from_black_alpha(if r.hovered() { 200 } else { 140 }));
            ui.painter().galley(b.min + vec2(7.0, 4.0), g, Color32::WHITE);
            if r.clicked() { st.nodes.close = (1.0, pos2(0.5, 0.5)) }
        }
        let ratio = size.x / size.y;
        for (id, e, d) in [
            ("w", Rect::from_min_max(q.min, pos2(q.min.x + 8.0, q.max.y - 18.0)), vec2(1.0, 0.0)),
            ("s", Rect::from_min_max(pos2(q.min.x + 18.0, q.max.y - 8.0), q.max), vec2(0.0, 1.0)),
            ("sw", Rect::from_min_max(pos2(q.min.x, q.max.y - 18.0), pos2(q.min.x + 18.0, q.max.y)), vec2(1.0, 1.0)),
        ] {
            let g = ui.interact(e, ui.id().with(id), Sense::drag());
            if g.hovered() || g.dragged() { ctx.set_cursor_icon(match id { "w" => egui::CursorIcon::ResizeHorizontal, "s" => egui::CursorIcon::ResizeVertical, _ => egui::CursorIcon::ResizeNeSw }) }
            if let (true, Some(m)) = (g.dragged(), g.interact_pointer_pos()) {
                width = Some((if d.x > 0.0 { q.max.x - m.x } else { 0.0 }).max(if d.y > 0.0 { (m.y - q.min.y) * ratio } else { 0.0 }));
            }
        }
        let over = resp.contains_pointer() || ui.rect_contains_pointer(q);
        if over {
            let (wheel, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let nav = st.view.nav.take();
            let k = if st.view.fingers || nav.is_some() { 1.0 } else { (wheel * 0.003 * st.prefs.zoom_speed).exp() * pinch.powf(st.prefs.zoom_speed) };
            if let Some(n) = nav {
                closer(&mut st.nodes.close, n.zoom, ((n.middle - q.min) / q.size()).to_pos2());
                let (k, c) = st.nodes.close;
                st.nodes.close = if n.fit { (1.0, pos2(0.5, 0.5)) } else { (k, within(k, c - n.shift / q.size() / k)) };
            }
            if let (true, Some(m)) = (k != 1.0, ui.input(|i| i.pointer.hover_pos())) { closer(&mut st.nodes.close, k, ((m - q.min) / q.size()).to_pos2()) }
            // The corner mark only shows when it can be used.
            let c = q.left_bottom() + vec2(5.0, -5.0);
            for d in [5.0, 10.0] { ui.painter().line_segment([c - vec2(0.0, d), c + vec2(d, 0.0)], egui::Stroke::new(1.5_f32, theme::accent_hot())); }
        }
    });
    if let Some(w) = width { st.prefs.preview = w.clamp(120.0, 1600.0) }
    // At the very top of the node area, beside the view switches.
    let grid = if node_editor::grid_shown(st) { STRIP } else { 0.0 };
    let gap = if grid > 0.0 { 6.0 } else { 0.0 };
    let w = node_editor::header_width(st).min((p.view.min.x - p.free.min.x - GAP - grid - gap).max(48.0));
    float(ctx, "nodebar", Rect::from_min_size(pos2(p.free.min.x, p.view.min.y), vec2(w, STRIP)), 5.0, |ui| {
        egui::ScrollArea::horizontal().id_salt("nodebar").auto_shrink(false).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show_list(ui, |ui| bar(ui, |ui| node_editor::header(ui, st)));
    });
    if grid > 0.0 { float(ctx, "nodegrid", Rect::from_min_size(pos2(p.free.min.x + w + gap, p.view.min.y), vec2(grid, STRIP)), 5.0, |ui| bar(ui, |ui| node_editor::grid_button(ui, st))); }
}
/// Go closer to a point of the frame (0 to 1), which stays where it is.
fn closer(view: &mut (f32, Pos2), by: f32, at: Pos2) {
    let (k, c) = *view;
    let to = (k * by).clamp(1.0, 32.0);
    let off = at - pos2(0.5, 0.5);
    *view = (to, within(to, c + off / k - off / to));
}
/// The middle of what is shown, kept so that nothing past the picture's edges shows.
fn within(k: f32, c: Pos2) -> Pos2 { let m = 0.5 / k; pos2(c.x.clamp(m, 1.0 - m), c.y.clamp(m, 1.0 - m)) }
/// Width asked for, limited by the room left; always the shape of the picture.
fn preview_size(st: &Studio, p: &Plan) -> egui::Vec2 {
    let ratio = st.project.width as f32 / st.project.height.max(1) as f32;
    let h = (st.prefs.preview.clamp(120.0, (p.free.width() - 120.0).max(121.0)) / ratio).min(p.free.height().max(60.0));
    vec2(h * ratio, h)
}

fn card(ui: &Ui, r: Rect) { ui.painter().rect(r, 14.0, theme::panel(), egui::Stroke::new(1.0_f32, theme::edge())); }
/// A panel on its own layer, so it always wins the pointer over the canvas below.
fn float(ctx: &egui::Context, id: impl std::hash::Hash, r: Rect, pad: f32, f: impl FnOnce(&mut Ui)) {
    egui::Area::new(Id::new(("float", id))).order(Order::Middle).fixed_pos(r.min).movable(false).constrain(false).show(ctx, |ui| {
        let (q, _) = ui.allocate_exact_size(r.size(), Sense::click_and_drag());
        card(ui, q);
        let inner = q.shrink(pad);
        if !inner.is_positive() { return }
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(inner).id_salt("body"));
        c.set_clip_rect(q.shrink(pad.min(4.0)));
        f(&mut c);
    });
}
fn bar(ui: &mut Ui, f: impl FnOnce(&mut Ui)) {
    ui.horizontal_centered(|ui| { ui.spacing_mut().item_spacing.x = 3.0; ui.add_space(3.0); f(ui) });
}
#[derive(Clone, Copy, PartialEq)]
enum Edge { Top, Bottom, Left, Right }
/// Resize handle on one edge. Returns the drag since the last frame.
fn grip(ui: &mut Ui, r: Rect, e: Edge) -> f32 {
    let (g, bar) = match e {
        Edge::Top => (Rect::from_min_size(r.min, vec2(r.width(), 8.0)), Rect::from_center_size(pos2(r.center().x, r.min.y + 4.5), vec2(44.0, 3.0))),
        Edge::Bottom => (Rect::from_min_max(pos2(r.min.x + 10.0, r.max.y - 9.0), r.max - vec2(10.0, 0.0)), Rect::from_center_size(pos2(r.center().x, r.max.y - 4.5), vec2(44.0, 3.0))),
        Edge::Left => (Rect::from_min_size(r.min, vec2(8.0, r.height())), Rect::from_center_size(pos2(r.min.x + 4.5, r.center().y), vec2(3.0, 44.0))),
        Edge::Right => (Rect::from_min_max(pos2(r.max.x - 8.0, r.min.y), r.max), Rect::from_center_size(pos2(r.max.x - 4.5, r.center().y), vec2(3.0, 44.0))),
    };
    let clip = ui.clip_rect();
    ui.set_clip_rect(r);
    let resp = ui.interact(g, ui.id().with(("grip", e as u8)), Sense::drag());
    ui.set_clip_rect(clip);
    let hot = resp.hovered() || resp.dragged();
    let vertical = matches!(e, Edge::Top | Edge::Bottom);
    if hot { ui.ctx().set_cursor_icon(if vertical { egui::CursorIcon::ResizeVertical } else { egui::CursorIcon::ResizeHorizontal }) }
    ui.painter().rect_filled(bar, 1.5, if hot { theme::accent() } else { theme::outline() });
    if resp.dragged() { if vertical { resp.drag_delta().y } else { resp.drag_delta().x } } else { 0.0 }
}
fn close_button(ui: &mut Ui, head: Rect, id: impl std::hash::Hash) -> bool {
    let r = Rect::from_center_size(head.right_center() - vec2(13.0, 0.0), vec2(20.0, 20.0));
    let resp = ui.interact(r, ui.id().with(id), Sense::click());
    if resp.hovered() { ui.painter().rect_filled(r, 7.0, theme::hover()); }
    icons::paint(ui.painter(), r.center(), 13.0, &ic::X, if resp.hovered() { theme::strong() } else { theme::dim() });
    resp.on_hover_text("Close. Reopen it from the Window menu.").clicked()
}
/// Every panel: click to open or close it, drag it anywhere, or choose its place.
pub fn window_menu(ui: &mut Ui, st: &mut Studio) {
    const W: f32 = 210.0;
    ui.set_min_width(W);
    for s in Side::ALL {
        let (name, icon, color) = s.info();
        let on = st.prefs.place(s) != crate::prefs::Place::Closed;
        let (r, resp) = ui.allocate_exact_size(vec2(W, 28.0), Sense::click_and_drag());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, name));
        let hot = resp.hovered();
        if hot { ui.painter().rect_filled(r, 8.0, theme::hover()); }
        widgets::tick(ui.painter(), r.left_center() + vec2(7.0, 0.0), if on { 1.0 } else { 0.0 }, false, hot);
        icons::paint(ui.painter(), r.left_center() + vec2(42.0, 0.0), 17.0, icon, color);
        ui.painter().text(r.left_center() + vec2(58.0, 0.0), Align2::LEFT_CENTER, name, FontId::proportional(13.0), if hot { theme::strong() } else { theme::text() });
        if resp.clicked() { toggle_panel(st, s) }
        if resp.drag_started() { egui::DragAndDrop::set_payload(ui.ctx(), s); ui.close_menu() }
        resp.on_hover_text("Click to show or hide. Once shown, drag a panel by its title to put it where you want.");
    }
    ui.separator();
    if icons::entry(ui, &ic::PREFERENCES, "Preferences…").clicked() { st.show_prefs = true; ui.close_menu() }
    if icons::entry(ui, &ic::TIME, "Timeline tools…").clicked() { st.sheet.pick_exposure = Some(ui.ctx().screen_rect().center() + vec2(-120.0, 300.0)); ui.close_menu() }
}
/// Pill with icon and label.
/// What the menu of a page asks for.
enum PageAsk { Go(usize), Rename(usize), Copy(usize), Add(Kind), Delete(usize), Show(usize, bool), Move(usize, usize), Back }
fn page_icon(k: Kind) -> &'static Icon {
    match k { Kind::Draw => &ic::GREASEPENCIL, Kind::Xsheet => &ic::SPREADSHEET, Kind::Animate => &ic::GRAPH, _ => base_icon(k) }
}
fn base_icon(k: Kind) -> &'static Icon { if k.nodes() { &ic::NODE_COMPOSITING } else { &ic::VIEW3D } }
fn base(k: Kind) -> &'static str { if k.nodes() { "Based on the compositor" } else { "Based on the viewport" } }

/// The button of a page as it is drawn.
#[derive(Debug)]
struct Tab {
    /// Its own as long as it lives, wherever it goes.
    id: u32,
    x: f32,
    w: f32,
    /// How fast these two change.
    vx: f32,
    vw: f32,
    /// How visible, pointed at and held it is, from 0 to 1.
    seen: f32,
    hot: f32,
    lift: f32,
}
/// How hard the buttons are pushed to their places: there in about 0.15 s.
const PUSH: f32 = 44.0;
/// Push something to its place, like a magnet: it starts gently, speeds up, and slows down as it arrives. It
/// can change its mind on the way. `damp`: 1 stops right there, less goes a hair past and comes back. Says if
/// it is still moving.
fn push(v: &mut f32, speed: &mut f32, to: f32, dt: f32, force: f32, damp: f32) -> bool {
    let steps = (dt / 0.004).ceil().max(1.0);
    let h = dt / steps;
    for _ in 0..steps as usize {
        *speed += (force * force * (to - *v) - 2.0 * damp * force * *speed) * h;
        *v += *speed * h;
    }
    if (to - *v).abs() < 0.1 && speed.abs() < 6.0 { (*v, *speed) = (to, 0.0) }
    *v != to
}
/// Fade between 0 and 1. Says if it is not done yet.
fn glide(v: &mut f32, to: f32, dt: f32) -> bool {
    *v += (to - *v) * (1.0 - (-dt / 0.03).exp());
    if (to - *v).abs() < 0.01 { *v = to }
    *v != to
}
/// Icon and name of a page; the icon alone when it is narrow. `w`: the width it will have, once done growing.
fn page_button(p: &egui::Painter, r: Rect, icon: &Icon, name: &str, w: f32, c: Color32) {
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    if w < 50.0 { icons::paint(&p, r.center(), 17.0, icon, c); return }
    let mut job = egui::text::LayoutJob::simple_singleline(name.into(), FontId::proportional(12.5), c);
    job.wrap = egui::text::TextWrapping::truncate_at_width(w - 31.0);
    let g = p.layout_job(job);
    let x = (r.center().x - (g.size().x + 23.0) / 2.0).max(r.min.x + 4.0);
    icons::paint(&p, pos2(x + 8.0, r.center().y), 17.0, icon, c);
    p.galley(pos2(x + 23.0, r.center().y - g.size().y / 2.0), g, c);
}

#[cfg(test)]
mod tests {
    use super::*;
    const SIZES: [(f32, f32); 9] = [(LEAST[0], LEAST[1]), (LEAST[0], 1200.0), (2000.0, LEAST[1]), (MIN_SIZE[0], MIN_SIZE[1]), (1280.0, 720.0), (1345.0, 823.0), (1600.0, 950.0), (1920.0, 1080.0), (3840.0, 2160.0)];
    fn variants() -> Vec<Prefs> {
        let mut v = vec![Prefs::default(), Prefs { labels: true, ..Default::default() }, { let mut p = Prefs::default(); p.now().widths = [2000.0; 2]; p }];
        let mut one = Prefs::default();
        for s in Side::ALL { one.assign(s, true, None) }
        v.push(one);
        let mut none = Prefs::default();
        for g in &mut none.groups { g.visible = false }
        v.push(none);
        // Many pages.
        for n in [3, 30] { let mut many = Prefs::default(); for _ in 0..n { many.add_page(Kind::Viewport); } v.push(many) }
        for cols in [1, 8] { v.push(Prefs { cols, labels: true, ..Default::default() }) }
        v
    }
    #[test]
    fn the_xsheet_tools_go_on_in_another_column_when_short() {
        let width = |h: f32| {
            let (ctx, mut st) = (egui::Context::default(), Studio::new());
            for _ in 0..8 {
                let _ = ctx.run(Default::default(), |ctx| { egui::CentralPanel::default().show(ctx, |ui| editor(ui, &mut st, Side::Xsheet, Rect::from_min_size(pos2(10.0, 10.0), vec2(400.0, h)), false)); });
            }
            ctx.data(|d| d.get_temp::<f32>(Id::new("xsheet tools width"))).unwrap_or(timeline::TOOLS)
        };
        let (tall, short) = (width(800.0), width(400.0));
        assert_eq!(tall, timeline::TOOLS, "one column");
        assert_eq!(short, timeline::TOOLS * 2.0 + 4.0, "two columns");
    }
    #[test]
    fn panels_never_overlap_and_stay_inside() {
        for (w, h) in SIZES {
            for base in variants() {
                for (b, page) in [(0.0, 0), (270.0, 0), (5000.0, 0), (270.0, 1), (300.0, 2), (300.0, 3)] {
                    let mut p = base.clone();
                    p.page = page;
                    p.now().bottom = b;
                    for dock in [p.cur().dock.clone(), vec![], vec![Side::Xsheet], vec![Side::Graph, Side::Node]] {
                        p.now().dock = dock;
                        let l = plan(w, h, &p);
                        let all: Vec<Rect> = [l.menu, l.modes, l.options, l.right, l.view, l.left, l.tools, l.bottom, l.play].into_iter().filter(|r| r.width() > 0.0).collect();
                        let win = Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h));
                        for (i, a) in all.iter().enumerate() {
                            assert!(win.contains_rect(*a), "{w}x{h}: {a:?} leaves the window");
                            for c in all.iter().skip(i + 1) { assert!(!a.intersects(*c), "{w}x{h} page {page} bottom {b}: {a:?} overlaps {c:?}") }
                        }
                        assert!(l.free.height() >= 120.0 && l.free.width() >= 150.0, "{w}x{h} {:?}", l.free);
                        // Menus, modes, tool properties, right panel: strictly in that order, on the top edge.
                        let row = [l.menu, l.modes, l.options, l.right];
                        for (a, b) in row.iter().zip(&row[1..]) { assert!(a.max.x <= b.min.x && a.min.y == GAP && b.min.y == GAP) }
                        assert!(l.options.width() >= if w < MIN_SIZE[0] { 44.0 } else { 60.0 }, "{w}x{h} {:?}", l.options);
                        assert_eq!((l.view.max.x, l.view.min.y), (l.options.max.x, l.options.max.y + GAP));
                        if p.list(true).contains(&Side::Xsheet) { assert_eq!(l.right.max.y, h - GAP, "the Xsheet runs the full height") }
                        assert!(host(&p).is_some() != (l.play.width() > 0.0), "playback is always somewhere, once");
                    }
                }
            }
        }
    }
    #[test]
    fn cards_fill_their_stack_exactly() {
        for room in [300.0, 420.0, 700.0, 1400.0] {
            for n in 1..=7 {
                for full in [60.0, 140.0, 500.0, 4000.0] {
                    for open in [0.0, 0.5, 1.0] {
                        let h = share(room, &vec![room * 0.6; n], &vec![full; n], &vec![open; n]);
                        let total = h.iter().sum::<f32>() + CARD_GAP * (n - 1) as f32;
                        assert!(total <= room + 0.5, "{n} cards in {room}: {total}");
                        assert!(h.iter().all(|x| *x >= HEAD - 0.01));
                        if open == 1.0 && room > HEAD * n as f32 + CARD_GAP * (n - 1) as f32 { assert!(total >= room - 0.5, "{n} cards leave a gap in {room}: {total}") }
                        if open == 1.0 { assert!(h[..n - 1].iter().all(|x| *x <= full.max(HEAD) + 0.01), "only the last may be taller than its contents: {h:?}") }
                        if open == 0.0 { assert!(h.iter().all(|x| *x <= HEAD + 0.01), "folded: titles only") }
                    }
                }
            }
        }
    }
    #[test]
    fn spare_room_goes_to_the_panels_with_more_to_show() {
        // Color, whole at 340, over the Brushes list.
        let h = share(900.0, &[540.0, 450.0], &[340.0, 4000.0], &[1.0, 1.0]);
        assert!((h[0] - 340.0).abs() < 0.5 && (h[1] - (900.0 - CARD_GAP - 340.0)).abs() < 0.5, "{h:?}");
        // The other way round, the list still takes it.
        let h = share(900.0, &[450.0, 540.0], &[4000.0, 340.0], &[1.0, 1.0]);
        assert!((h[1] - 340.0).abs() < 0.5 && (h[0] - 552.0).abs() < 0.5, "{h:?}");
        // The last one folded: the one above goes down to its title.
        let h = share(900.0, &[540.0, 450.0], &[340.0, 4000.0], &[1.0, 0.0]);
        assert!((h[1] - HEAD).abs() < 0.5 && (h[0] - (900.0 - CARD_GAP - HEAD)).abs() < 0.5, "{h:?}");
    }
    #[test]
    fn every_shown_tool_fits() {
        for (w, h) in SIZES {
            for p in variants().into_iter().filter(|p| p.cols == 0) {
                let l = plan(w, h, &p);
                let s = tools_size(&p.shown(), l.cols, p.labels);
                assert!(s.y <= l.tools.height() + 0.5 && s.x <= l.tools.width() + 0.5, "{w}x{h}: {} columns", l.cols);
            }
        }
    }
    #[test]
    fn tool_labels_fit_their_cells() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let _ = ctx.run(Default::default(), |ctx| { egui::CentralPanel::default().show(ctx, |ui| {
            for t in tools::TOOLS {
                let g = ui.painter().layout_no_wrap(t.label().into(), FontId::proportional(9.5), theme::strong());
                assert!(g.size().x <= cell(true).x - 3.0, "{:?}: {}", t, g.size().x);
            }
        }); });
    }
}

//! User preferences: interface scale, toolbar contents and panel assignment.
use crate::areas::Side;
use crate::tools::{Tool, GROUPS, TOOLS};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Group { pub name: String, pub visible: bool, pub tools: Vec<(Tool, bool)> }

/// A panel in its own window: position and size.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Floating { pub side: Side, pub rect: [f32; 4] }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place { Left, Right, Bottom, Float, Closed }
/// Where a closed panel was, to open there again: its place in a stack, with the panel it came
/// before, or its window.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Shut { pub side: Side, zone: Zone, before: Option<Side>, window: Option<[f32; 4]> }
/// Where panels can be docked.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Zone { Left, Right, Bottom }
/// Layout generation: older files get the current default panels once.
const VERSION: u32 = 4;
/// The pages of a new install, in their order.
pub const DRAW: usize = 0;
pub const XSHEET: usize = 1;
pub const ANIMATE: usize = 2;
pub const COMPOSE: usize = 3;
fn oldest() -> u32 { 0 }

/// What a page is made for. It gives its icon, its first panels, and what fills its middle.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Kind { Draw, Xsheet, Animate, Compose, #[default] Viewport, Compositor }
impl Kind {
    pub const FIRST: [Kind; 4] = [Kind::Draw, Kind::Xsheet, Kind::Animate, Kind::Compose];
    /// The compositor fills the page, instead of the viewport.
    pub fn nodes(self) -> bool { matches!(self, Kind::Compose | Kind::Compositor) }
    pub fn name(self) -> &'static str {
        match self { Kind::Draw => "Draw", Kind::Xsheet => "Xsheet", Kind::Animate => "Animate", Kind::Compose => "Compose", _ => "Page" }
    }
}

/// Panels of one page: both stacks, windows, folded cards, sizes.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    /// Name of the page. Empty in files older than 0.2.48, which only had the first four.
    pub name: String,
    pub kind: Kind,
    /// Left out of the bar, unless it is the page on screen.
    pub hidden: bool,
    pub left: Vec<Side>,
    pub right: Vec<Side>,
    pub floating: Vec<Floating>,
    pub folded: Vec<Side>,
    /// Closed panels, with the place each one had.
    pub shut: Vec<Shut>,
    /// Height wanted by each card, as a share of its stack, in the order of `Side::ALL`.
    pub heights: Vec<f32>,
    /// Cards side by side at the bottom, and the share of the width each one takes.
    pub dock: Vec<Side>,
    pub spans: Vec<f32>,
    /// Shared width of every card of the left and of the right stack.
    pub widths: [f32; 2],
    /// Height of the bottom panel.
    pub bottom: f32,
}
impl Default for Layout {
    fn default() -> Self { Layout { name: String::new(), kind: Kind::default(), hidden: false, left: vec![], right: vec![], floating: vec![], folded: vec![], shut: vec![], heights: vec![0.6, 0.5, 0.6, 0.5, 0.5, 0.6, 0.6, 0.7, 1.0, 0.7, 0.6], dock: vec![], spans: vec![1.0; 11], widths: [248.0, 286.0], bottom: 300.0 } }
}
impl Layout {
    pub fn page(kind: Kind) -> Self {
        use Side::*;
        let mut l = Layout { name: kind.name().into(), kind, ..Default::default() };
        // Shares of the cards that are on the page; the others keep the usual ones.
        let (heights, spans): (&[(Side, f32)], &[(Side, f32)]) = match kind {
            Kind::Xsheet => {
                (l.left, l.right) = (vec![Color, Brushes], vec![Xsheet]);
                (l.widths, l.bottom) = ([248.0, 508.0], 302.0);
                (&[(Color, 0.32), (Brushes, 0.68)], &[])
            }
            Kind::Animate => {
                (l.left, l.dock) = (vec![Stage, Properties], vec![Graph, Curve]);
                l.bottom = 532.0;
                (&[(Stage, 0.72), (Properties, 0.32)], &[(Graph, 0.855), (Curve, 0.145)])
            }
            Kind::Compose | Kind::Compositor => {
                l.dock = vec![Timeline];
                l.bottom = 410.0;
                (&[], &[])
            }
            _ => {
                (l.left, l.dock) = (vec![Color, Brushes], vec![Timeline]);
                (l.widths, l.bottom) = ([330.0, 286.0], 244.0);
                (&[(Color, 0.41), (Brushes, 0.58)], &[])
            }
        };
        let at = |s: Side| Side::ALL.iter().position(|x| *x == s).unwrap_or(0);
        for (s, v) in heights { l.heights[at(*s)] = *v }
        for (s, v) in spans { l.spans[at(*s)] = *v }
        l
    }
    fn sane(&mut self) {
        let mut seen = vec![];
        for l in [&mut self.left, &mut self.right, &mut self.dock] { l.retain(|s| !seen.contains(s) && { seen.push(*s); true }) }
        self.shut.retain(|x| x.window.is_none_or(|r| r.iter().all(|v| v.is_finite())));
        self.floating.retain(|f| f.rect.iter().all(|v| v.is_finite()) && !seen.contains(&f.side) && { seen.push(f.side); true });
        let d = Layout::default();
        for (v, d) in [(&mut self.heights, &d.heights), (&mut self.spans, &d.spans)] {
            v.truncate(d.len());
            while v.len() < d.len() { v.push(d[v.len()]) }
        }
        for (w, d) in self.widths.iter_mut().zip(d.widths) { if !w.is_finite() { *w = d } }
        for (h, d) in self.heights.iter_mut().zip(d.heights).chain(self.spans.iter_mut().zip(d.spans)) { if !h.is_finite() || *h <= 0.0 { *h = d } }
        if !self.bottom.is_finite() { self.bottom = d.bottom }
    }
}
fn pages() -> Vec<Layout> { Kind::FIRST.map(Layout::page).to_vec() }
/// The first default pages, which files of versions 2 and 3 were arranged from.
pub fn first_pages() -> Vec<Layout> {
    use Side::*;
    [DRAW, XSHEET, ANIMATE, COMPOSE].map(|i| {
        let (left, right, dock, bottom) = match i {
            XSHEET => (vec![Color, Brushes, Properties], vec![Xsheet], vec![], 300.0),
            ANIMATE => (vec![Stage], vec![Properties, Curve], vec![Timeline, Graph], 350.0),
            COMPOSE => (vec![Color, Brushes], vec![Node, Properties], vec![Timeline], 300.0),
            _ => (vec![Color, Brushes], vec![Scene, Properties], vec![Timeline], 300.0),
        };
        let widths = [248.0, if i == XSHEET { 400.0 } else { 286.0 }];
        Layout { name: Kind::FIRST[i].name().into(), kind: Kind::FIRST[i], left, right, dock, bottom, widths, ..Default::default() }
    }).to_vec()
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
pub enum FxOpen { #[default] AsLeft, Shown, Hidden }
/// How many recent scenes are remembered (the splash screen scrolls through them).
pub const RECENT: usize = 40;
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    #[serde(default = "oldest")]
    pub version: u32,
    pub scale: f32,
    pub theme: crate::theme::Theme,
    pub accent: [u8; 3],
    pub labels: bool,
    pub groups: Vec<Group>,
    /// Never empty. Saved apart from the `pages` of versions before 0.2.48, which wanted exactly four
    /// and would drop every preference otherwise.
    #[serde(rename = "tabs")]
    pub pages: Vec<Layout>,
    /// Page on screen: every layout call applies to it.
    #[serde(skip)]
    pub page: usize,
    /// Compositor tools in their order, and whether each one is shown.
    pub node_tools: Vec<(crate::node_editor::NodeTool, bool)>,
    /// Toolbar columns; 0 picks as few as fit.
    pub cols: usize,
    /// Exposure tools left out of the bar.
    pub hidden_exposure: Vec<String>,
    pub keys: crate::shortcuts::Keymap,
    /// Width of the compositor preview.
    pub preview: f32,
    /// Kind of the layers made by New layer, and of the first layer of a new document.
    pub layer_kind: crate::model::LevelKind,
    /// How fast the wheel and Ctrl + middle drag zoom the viewer and the compositor, and Ctrl + middle drag
    /// the Timeline; 1 is the usual speed.
    pub zoom_speed: f32,
    /// Two fingers on a trackpad move the view, as on a touch screen; otherwise they zoom, as a wheel.
    pub trackpad: bool,
    /// The same for the graph editor, for its frames (x) and values (y) apart.
    pub graph_zoom: [f32; 2],
    /// Middle-button pan speed in the Timeline and the Xsheet; 1 is the usual speed.
    pub timeline_pan: f32,
    /// Scenes opened or saved lately, newest first.
    pub recent: Vec<PathBuf>,
    /// The splash screen shows recent scenes as a grid of pictures (or as a list).
    pub recent_grid: bool,
    /// The splash screen's size once resized: its width, and the height of its panes.
    pub welcome_size: Option<[f32; 2]>,
    /// Favourite brushes, and the last used ones, the latest first (`brush_panel::key`).
    pub brush_favourites: Vec<String>,
    pub brush_recent: Vec<String>,
    /// Addons turned off, by identifier.
    pub addons_off: Vec<String>,
    /// Folders of the addons whose Python may run.
    pub addons_trusted: Vec<String>,
    /// The Python for addons, when it is not the one found by itself.
    pub python: Option<std::path::PathBuf>,
    /// Effects worked out on the graphics card (the CPU if false, or if there is none).
    pub gpu_effects: bool,
    /// Whether effects show in the viewer when a scene is opened or made.
    pub fx_open: FxOpen,
    /// The Color panel with its HSV and RGB sliders.
    pub color_advanced: bool,
    /// The Color panel has a place for a reference picture.
    pub color_reference: bool,
    /// Pies changed from what their addon gives, by `addon/menu`.
    pub pies: std::collections::BTreeMap<String, crate::pies::Choice>,
    /// Pies the user made.
    pub own_pies: Vec<crate::pies::Own>,
    /// Menus of addons the user deleted, by `addon/menu`. They can be brought back.
    pub gone_pies: Vec<String>,
    /// The look of every pie that has none of its own (the only one, until 0.2.12).
    pub pie_style: crate::pies::Style,
    /// Blend modes, opacity and masks shown in the viewer as it draws, without effect preview.
    pub quick_mix: bool,
    /// Blend modes show in the viewer even while effects are hidden.
    pub quick_blends: bool,
    /// Nodes moved in the compositor go from dot to dot of its grid.
    pub node_grid: bool,
    /// Width of the layers list floating over the timeline.
    pub layers: f32,
    /// New layers, and the layers of a new document, start with their onion skin on.
    pub onion_new_layers: bool,
    /// Read pen pressure through Wintab when the tablet driver does not use Windows Ink; on a Mac and Linux, read it at all.
    pub wintab: bool,
    /// Default onion skin tints: frames before, frames after.
    pub onion_tints: [[u8; 3]; 2],
    /// How the out of peg tool behaves.
    pub peg: crate::pegs::Settings,
    /// New scenes: drawing on a held frame makes a new drawing there.
    pub create_in_hold: bool,
    /// Changing a value adds its keyframe by itself.
    pub auto_key: bool,
    /// Scene files open in AniNim with a double click and show its file icon.
    pub associate: bool,
    /// Brush last used on each recent scene file, the latest first.
    pub scene_brushes: Vec<(PathBuf, String)>,
    /// The same for the eraser's brush.
    pub scene_erasers: Vec<(PathBuf, String)>,
    /// Brush the eraser used last, by name, for new scenes.
    pub eraser_brush: String,
    /// Brush sizes a drag stops at, from the smallest.
    pub size_marks: Vec<f32>,
    /// Copies of the scene are kept aside while it has unsaved changes.
    pub autosave: bool,
    /// Minutes between two copies.
    pub autosave_minutes: u32,
    /// The sound of a frame is heard when the playhead is moved onto it.
    pub scrub_sound: bool,
}
/// How many last used brushes are kept.
pub const RECENT_BRUSHES: usize = 8;
/// Onion skin tints of a new document.
pub const ONION_TINTS: [[u8; 3]; 2] = [[230, 60, 60], [60, 190, 80]];
pub fn default_groups() -> Vec<Group> {
    GROUPS.iter().map(|g| Group { name: g.0.into(), visible: true, tools: g.1.iter().map(|t| (*t, true)).collect() }).collect()
}
impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            node_grid: false,
            version: VERSION, scale: 1.0, theme: Default::default(), accent: crate::theme::DEFAULT_ACCENT, labels: false, groups: default_groups(), pages: pages(), page: 0, cols: 0, node_tools: crate::node_editor::NodeTool::defaults(),
            hidden_exposure: crate::timeline::EXPOSURE_OFF.iter().map(|s| s.to_string()).collect(), keys: Default::default(), preview: 300.0, layer_kind: crate::model::LevelKind::Raster, zoom_speed: 1.0, trackpad: true, graph_zoom: [1.0, 1.0], timeline_pan: 1.0, recent: vec![], layers: 372.0, onion_new_layers: true, wintab: true, onion_tints: ONION_TINTS, peg: Default::default(), create_in_hold: false, auto_key: false, associate: true, scene_brushes: vec![], scene_erasers: vec![], eraser_brush: String::new(), size_marks: vec![], autosave: true, autosave_minutes: 2, scrub_sound: true, recent_grid: false, welcome_size: None, brush_favourites: vec![], brush_recent: vec![], addons_off: vec![], addons_trusted: vec![], python: None, gpu_effects: true, fx_open: FxOpen::AsLeft, color_advanced: false, color_reference: true, pies: Default::default(), own_pies: vec![], gone_pies: vec![], pie_style: Default::default(), quick_mix: true, quick_blends: false,
        }
    }
}

impl Prefs {
    /// Repair a file written by another version: nothing missing, nothing twice.
    pub fn sane(mut self) -> Self {
        self.scale = if self.scale.is_finite() { self.scale.clamp(0.6, 2.0) } else { 1.0 };
        let speed = |v: f32| if v.is_finite() { v.clamp(0.1, 4.0) } else { 1.0 };
        self.zoom_speed = speed(self.zoom_speed);
        self.graph_zoom = self.graph_zoom.map(speed);
        self.timeline_pan = speed(self.timeline_pan);
        self.autosave_minutes = self.autosave_minutes.clamp(1, 60);
        self.size_marks.retain(|m| m.is_finite() && *m > 0.0);
        self.size_marks.sort_by(f32::total_cmp);
        // The two pickers became one, shown if either was.
        let picker = self.groups.iter().any(|g| g.tools.contains(&(Tool::StylePicker, true)));
        for t in self.groups.iter_mut().flat_map(|g| &mut g.tools).filter(|t| t.0 == Tool::StylePicker) { t.1 = picker }
        let mut seen = vec![];
        for g in &mut self.groups { g.tools.retain(|t| !seen.contains(&t.0) && { seen.push(t.0); true }) }
        for (name, list) in GROUPS {
            for t in list.iter().filter(|t| !seen.contains(t)) {
                match self.groups.iter_mut().find(|g| g.name == name) {
                    Some(g) => g.tools.push((*t, true)),
                    None => self.groups.push(Group { name: name.into(), visible: true, tools: vec![(*t, true)] }),
                }
            }
        }
        if self.version < VERSION {
            self.pages = pages();
            self.version = VERSION;
        }
        if self.pages.is_empty() { self.pages = pages() }
        for (i, l) in self.pages.iter_mut().enumerate() {
            if l.name.trim().is_empty() {
                if let Some(k) = Kind::FIRST.get(i) { l.kind = *k }
                l.name = l.kind.name().into();
            }
            l.sane();
        }
        self.page = self.page.min(self.pages.len() - 1);
        self.leave_hidden();
        self.cols = self.cols.min(8);
        // Nothing twice, nothing lost.
        let mut seen = vec![];
        self.node_tools.retain(|t| !seen.contains(&t.0) && { seen.push(t.0); true });
        use crate::node_editor::NodeTool;
        let new_grid = !seen.contains(&NodeTool::Grid);
        for t in NodeTool::ALL { if !seen.contains(&t) { self.node_tools.push((t, t == NodeTool::Grid)) } }
        // The grid came with the button that arranges the nodes, shown too from then on.
        if new_grid { for t in &mut self.node_tools { t.1 |= t.0 == NodeTool::Arrange } }
        for w in [&mut self.layers, &mut self.preview] {
            if !w.is_finite() { *w = 300.0 }
        }
        self
    }
    pub fn reset_tools(&mut self) { self.groups = default_groups(); self.labels = false }
    /// Layout of the page on screen.
    pub fn cur(&self) -> &Layout { &self.pages[self.page] }
    pub fn now(&mut self) -> &mut Layout { &mut self.pages[self.page] }
    pub fn docked(&self, z: Zone) -> &[Side] { let l = self.cur(); match z { Zone::Left => &l.left, Zone::Right => &l.right, Zone::Bottom => &l.dock } }
    /// Cards of a side stack.
    pub fn list(&self, right: bool) -> &[Side] { self.docked(if right { Zone::Right } else { Zone::Left }) }
    pub fn place(&self, s: Side) -> Place {
        let l = self.cur();
        if l.left.contains(&s) { Place::Left } else if l.right.contains(&s) { Place::Right } else if l.dock.contains(&s) { Place::Bottom }
        else if l.floating.iter().any(|f| f.side == s) { Place::Float } else { Place::Closed }
    }
    /// Close a panel. It keeps its place for the next time.
    pub fn close(&mut self, s: Side) {
        let l = self.cur();
        let window = l.floating.iter().find(|f| f.side == s).map(|f| f.rect);
        let docked = [(Zone::Left, &l.left), (Zone::Right, &l.right), (Zone::Bottom, &l.dock)].into_iter()
            .find_map(|(z, v)| v.iter().position(|x| *x == s).map(|i| (z, v.get(i + 1).copied())));
        if window.is_none() && docked.is_none() { return }
        let (zone, before) = docked.unwrap_or((Self::home(s), None));
        self.take_out(s);
        self.now().shut.push(Shut { side: s, zone, before, window });
    }
    /// Open a closed panel where it was, or where such a panel usually goes.
    pub fn open(&mut self, s: Side) {
        if self.place(s) != Place::Closed { return }
        let was = self.cur().shut.iter().find(|x| x.side == s).cloned();
        match was {
            Some(Shut { window: Some(rect), .. }) => { self.take_out(s); self.now().floating.push(Floating { side: s, rect }) }
            Some(Shut { zone, before, .. }) => { let b = before.filter(|b| self.docked(zone).contains(b)); self.dock(s, zone, b) }
            None => self.dock(s, Self::home(s), None),
        }
        self.now().folded.retain(|f| *f != s);
    }
    fn take_out(&mut self, s: Side) {
        let l = self.now();
        l.shut.retain(|x| x.side != s);
        l.left.retain(|x| *x != s);
        l.right.retain(|x| *x != s);
        l.dock.retain(|x| *x != s);
        l.floating.retain(|f| f.side != s);
    }
    pub fn float(&mut self, s: Side, x: f32, y: f32) {
        self.take_out(s);
        let l = self.now();
        l.folded.retain(|f| *f != s);
        l.floating.push(Floating { side: s, rect: if s.wide() { [(x - 220.0).max(20.0), y, 720.0, 340.0] } else { [x, y, 280.0, 340.0] } });
    }
    /// Put a card in a side stack, before another card or at the end.
    #[cfg(test)]
    pub fn assign(&mut self, s: Side, right: bool, before: Option<Side>) { self.dock(s, if right { Zone::Right } else { Zone::Left }, before) }
    /// Put a card in a zone, before another card or at the end.
    pub fn dock(&mut self, s: Side, z: Zone, before: Option<Side>) {
        if before == Some(s) { return }
        self.take_out(s);
        let l = self.now();
        let l = match z { Zone::Left => &mut l.left, Zone::Right => &mut l.right, Zone::Bottom => &mut l.dock };
        let i = before.and_then(|b| l.iter().position(|x| *x == b)).unwrap_or(l.len());
        l.insert(i, s);
    }
    /// Zone a closed panel opens in.
    pub fn home(s: Side) -> Zone { match s { Side::Color | Side::Brushes => Zone::Left, Side::Timeline | Side::Graph => Zone::Bottom, _ => Zone::Right } }
    pub fn folded(&self, s: Side) -> bool { self.cur().folded.contains(&s) }
    pub fn fold(&mut self, s: Side) { let l = self.now(); if l.folded.contains(&s) { l.folded.retain(|x| *x != s) } else { l.folded.push(s) } }
    /// Default layouts, keeping everything else.
    pub fn reset_layout(&mut self) {
        for l in &mut self.pages { *l = Layout { name: std::mem::take(&mut l.name), hidden: l.hidden, ..Layout::page(l.kind) } }
    }
    /// A page name nobody has yet: this one, or with a number after it.
    fn free_name(&self, name: &str) -> String {
        let taken = |n: &str| self.pages.iter().any(|l| l.name == n);
        if !taken(name) { return name.into() }
        let stem = name.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end();
        let stem = if stem.is_empty() { name } else { stem };
        (2..).map(|i| format!("{stem} {i}")).find(|n| !taken(n)).unwrap_or_default()
    }
    /// Add a page after the others. Gives its place.
    pub fn add_page(&mut self, kind: Kind) -> usize {
        let name = self.free_name(kind.name());
        self.pages.push(Layout { name, ..Layout::page(kind) });
        self.pages.len() - 1
    }
    /// Copy a page, its panels as they are, right after it. Gives the place of the copy.
    pub fn copy_page(&mut self, i: usize) -> usize {
        let l = Layout { name: self.free_name(&self.pages[i].name), hidden: false, ..self.pages[i].clone() };
        self.pages.insert(i + 1, l);
        if self.page > i { self.page += 1 }
        i + 1
    }
    /// Take a page away, unless it is the only one. The page on screen stays, or its neighbour comes.
    pub fn remove_page(&mut self, i: usize) -> Option<Layout> {
        if self.pages.len() < 2 || i >= self.pages.len() { return None }
        let l = self.pages.remove(i);
        if self.page > i { self.page -= 1 }
        self.page = self.page.min(self.pages.len() - 1);
        self.leave_hidden();
        Some(l)
    }
    /// Pages with a button in the bar: those not hidden, and always the one on screen.
    pub fn tabs(&self) -> Vec<usize> { (0..self.pages.len()).filter(|i| *i == self.page || !self.pages[*i].hidden).collect() }
    /// Whether a page can be hidden: one always stays shown.
    pub fn can_hide(&self, i: usize) -> bool { self.pages.iter().enumerate().any(|(k, l)| k != i && !l.hidden) }
    /// Show a page in the bar, or hide it. Hidden, the page on screen gives way to its nearest neighbour.
    pub fn show_page(&mut self, i: usize, on: bool) {
        if i >= self.pages.len() || !on && !self.can_hide(i) { return }
        self.pages[i].hidden = !on;
        if i == self.page { self.leave_hidden() }
    }
    fn leave_hidden(&mut self) {
        if !self.cur().hidden { return }
        match (0..self.pages.len()).filter(|i| !self.pages[*i].hidden).min_by_key(|i| i.abs_diff(self.page)) {
            Some(i) => self.page = i,
            None => self.now().hidden = false,
        }
    }
    /// Put a page at the place of another; those between move over. The page on screen stays.
    pub fn move_page(&mut self, from: usize, to: usize) {
        if from >= self.pages.len() || to >= self.pages.len() { return }
        let l = self.pages.remove(from);
        self.pages.insert(to, l);
        self.page = match self.page {
            p if p == from => to,
            p if from < p && p <= to => p - 1,
            p if to <= p && p < from => p + 1,
            p => p,
        };
    }
    pub fn rename_page(&mut self, i: usize, name: &str) {
        let name: String = name.trim().chars().take(40).collect();
        if let (Some(l), false) = (self.pages.get_mut(i), name.is_empty()) { l.name = name }
    }
    pub fn remember(&mut self, p: &std::path::Path) {
        self.recent.retain(|r| r != p);
        self.recent.insert(0, p.to_path_buf());
        self.recent.truncate(RECENT);
    }

    pub fn move_tool(&mut self, t: Tool, before: Tool) {
        if t == before { return }
        let mut item = None;
        for g in &mut self.groups { if let Some(i) = g.tools.iter().position(|x| x.0 == t) { item = Some(g.tools.remove(i)) } }
        let Some(item) = item else { return };
        for g in &mut self.groups { if let Some(i) = g.tools.iter().position(|x| x.0 == before) { g.tools.insert(i, item); return } }
    }
    pub fn tool_to_group(&mut self, t: Tool, to: usize) {
        if to >= self.groups.len() { return }
        let mut item = None;
        for g in &mut self.groups { if let Some(i) = g.tools.iter().position(|x| x.0 == t) { item = Some(g.tools.remove(i)) } }
        if let Some(i) = item { self.groups[to].tools.push(i) }
    }
    pub fn move_group(&mut self, from: usize, to: usize) {
        if from < self.groups.len() && to < self.groups.len() { let g = self.groups.remove(from); self.groups.insert(to, g) }
    }
    /// Tools on the bar, group by group.
    pub fn shown(&self) -> Vec<Vec<Tool>> {
        self.groups.iter().filter(|g| g.visible).map(|g| g.tools.iter().filter(|t| t.1).map(|t| t.0).collect::<Vec<_>>()).filter(|v| !v.is_empty()).collect()
    }

    fn path() -> Option<PathBuf> { Some(data_dir()?.join("preferences.json")) }
    /// Read a preferences file. The single layout of version 2 becomes the one of the Draw page.
    fn parse(t: &str) -> Option<Self> {
        let v: serde_json::Value = serde_json::from_str(t).ok()?;
        let mut p: Prefs = serde_json::from_value(v.clone()).ok()?;
        if let (None, Some(old)) = (v.get("tabs"), v.get("pages")) {
            p.pages = serde_json::from_value(old.clone()).ok()?;
            for k in Kind::FIRST.into_iter().skip(p.pages.len()) { p.pages.push(Layout::page(k)) }
        }
        if p.version == 2 {
            let get = |k: &str| v.get(k).cloned().unwrap_or(serde_json::Value::Null);
            p.pages = first_pages();
            let l = &mut p.pages[DRAW];
            if let Ok(x) = serde_json::from_value(get("left")) { l.left = x }
            if let Ok(x) = serde_json::from_value(get("right")) { l.right = x }
            if let Ok(x) = serde_json::from_value(get("floating")) { l.floating = x }
            if let Ok(x) = serde_json::from_value(get("folded")) { l.folded = x }
            if let Ok(x) = serde_json::from_value(get("widths")) { l.widths = x }
            p.version = VERSION;
        }
        if p.version == 3 {
            // The timeline, the Xsheet and the curves were fixed: they become panels where they were.
            let old = v.get("pages").and_then(|x| x.as_array()).cloned().unwrap_or_default();
            for (i, d) in first_pages().into_iter().enumerate() {
                let l = &mut p.pages[i];
                l.dock = d.dock;
                if i == XSHEET { l.right = d.right; l.widths[1] = v.get("xsheet_w").and_then(|w| w.as_f64()).map_or(400.0, |w| w as f32) }
                // Their titles take some room.
                if old.get(i).is_some_and(|o| o.get("bottom").is_some()) { l.bottom += 32.0 }
            }
            p.version = VERSION;
        }
        Some(p.sane())
    }
    pub fn load() -> Self {
        #[cfg(target_arch = "wasm32")]
        return crate::web::recall().and_then(|t| Self::parse(&t)).unwrap_or_default().sane();
        #[cfg(not(target_arch = "wasm32"))]
        Self::path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| Self::parse(&t)).unwrap_or_default().sane()
    }
    pub fn save(&self) -> Result<(), String> {
        #[cfg(target_arch = "wasm32")]
        { crate::web::keep(&serde_json::to_string(self).map_err(|e| e.to_string())?); Ok(()) }
        #[cfg(not(target_arch = "wasm32"))]
        self.write()
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn write(&self) -> Result<(), String> {
        let p = Self::path().ok_or("no settings folder")?;
        std::fs::create_dir_all(p.parent().unwrap_or(&p)).map_err(|e| e.to_string())?;
        std::fs::write(p, serde_json::to_string(self).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
    }
}

/// The folder that holds the settings folder: `%APPDATA%` on Windows, `~/Library/Application Support`
/// on a Mac, `$XDG_CONFIG_HOME` or `~/.config` on Linux.
#[cfg(not(test))]
fn settings_base() -> Option<PathBuf> {
    let var = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) { return var("APPDATA") }
    if cfg!(target_os = "macos") { return Some(var("HOME")?.join("Library/Application Support")) }
    // A relative path there is to be ignored, says the standard.
    var("XDG_CONFIG_HOME").filter(|p| p.is_absolute()).or_else(|| Some(var("HOME")?.join(".config")))
}
/// Tests save brushes, preferences and palettes as the app does: they get an empty folder of
/// their own, never the user's.
#[cfg(test)]
fn settings_base() -> Option<PathBuf> {
    static BASE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    Some(BASE.get_or_init(|| {
        let d = std::env::temp_dir().join(format!("aninim-tests-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }).clone())
}
/// The settings folder was called `Aninim` up to 0.2.11: give it the app's present spelling. Windows
/// finds it under either one, so nothing is lost if this fails (another window may be using it).
pub fn respell_data_dir() { if let Some(b) = settings_base() { respell(&b) } }
fn respell(base: &std::path::Path) {
    let has = |n: &str| std::fs::read_dir(base).into_iter().flatten().flatten().any(|e| e.file_name() == n);
    if has("Aninim") && !has("AniNim") { let _ = std::fs::rename(base.join("Aninim"), base.join("AniNim")); }
}
/// Where preferences, brushes and palettes are kept: `AniNim` in `settings_base`. Settings from the
/// app's earlier names (`%APPDATA%/Aninime`, then `%APPDATA%/Tahoma2D RS`) are copied over the
/// first time; the old folder is left as it was.
pub fn data_dir() -> Option<PathBuf> {
    let base = settings_base()?;
    let dir = base.join("AniNim");
    let old = ["Aninime", "Tahoma2D RS"].iter().map(|n| base.join(n)).find(|d| d.is_dir()).unwrap_or_default();
    if !dir.exists() && old.is_dir() {
        if std::fs::create_dir_all(&dir).is_ok() {
            for e in std::fs::read_dir(&old).into_iter().flatten().flatten() {
                if e.path().is_file() { let _ = std::fs::copy(e.path(), dir.join(e.file_name())); }
            }
        }
    }
    Some(dir)
}
/// Interface scale that still leaves the layout its minimum size.
pub fn effective_scale(wanted: f32, native: [f32; 2], min: [f32; 2]) -> f32 {
    wanted.min(native[0] / min[0]).min(native[1] / min[1]).max(0.5)
}

const _: () = assert!(TOOLS.len() == 26);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tests_never_write_in_the_users_settings() {
        let d = data_dir().unwrap();
        assert!(d.starts_with(std::env::temp_dir()), "{d:?}");
        if let Some(a) = std::env::var_os("APPDATA") { assert!(!d.starts_with(a), "{d:?}") }
    }
    #[test]
    fn the_settings_folder_takes_the_new_spelling_with_all_it_holds() {
        let b = std::env::temp_dir().join(format!("aninim-respell-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&b);
        std::fs::create_dir_all(b.join("Aninim/autosave")).unwrap();
        std::fs::write(b.join("Aninim/preferences.json"), "mine").unwrap();
        for _ in 0..2 {
            respell(&b);
            let names: Vec<_> = std::fs::read_dir(&b).unwrap().flatten().map(|e| e.file_name()).collect();
            assert_eq!(names, ["AniNim"]);
            assert_eq!(std::fs::read_to_string(b.join("AniNim/preferences.json")).unwrap(), "mine");
            assert!(b.join("AniNim/autosave").is_dir());
        }
        let _ = std::fs::remove_dir_all(&b);
    }
    #[test]
    fn the_two_pickers_became_one() {
        let old = r#"{"groups":[{"name":"Fill & Color","visible":true,"tools":[["StylePicker",false],["Fill",true],["RgbPicker",true]]}]}"#;
        let p = serde_json::from_str::<Prefs>(old).unwrap().sane();
        let found: Vec<bool> = p.groups.iter().flat_map(|g| &g.tools).filter(|t| t.0 == Tool::StylePicker).map(|t| t.1).collect();
        assert_eq!(found, [true]);
        assert_eq!(p.groups.iter().map(|g| g.tools.len()).sum::<usize>(), TOOLS.len());
    }
    #[test]
    fn tools_move_between_groups_and_hide() {
        let mut p = Prefs::default();
        p.move_tool(Tool::Zoom, Tool::Brush);
        assert!(p.shown()[1].starts_with(&[Tool::Zoom, Tool::Brush]));
        assert!(!p.shown()[4].contains(&Tool::Zoom));
        p.move_tool(Tool::Zoom, Tool::Zoom);
        p.tool_to_group(Tool::Zoom, 0);
        assert_eq!(p.shown()[0].last(), Some(&Tool::Zoom));
        p.move_group(0, 2);
        assert_eq!(p.groups[2].name, GROUPS[0].0);
        p.groups[2].visible = false;
        assert!(!p.shown().concat().contains(&Tool::Zoom));
        assert_eq!(p.groups.iter().map(|g| g.tools.len()).sum::<usize>(), TOOLS.len(), "nothing is ever lost");
    }
    #[test]
    fn cards_stack_and_move_between_panels() {
        let mut p = Prefs::default();
        p.assign(Side::Stage, false, Some(Side::Brushes));
        assert_eq!(p.list(false), [Side::Color, Side::Stage, Side::Brushes]);
        p.assign(Side::Brushes, false, Some(Side::Color));
        assert_eq!(p.list(false), [Side::Brushes, Side::Color, Side::Stage]);
        for s in Side::ALL { p.assign(s, true, None) }
        assert!(p.list(false).is_empty() && p.docked(Zone::Bottom).is_empty() && p.list(true).len() == Side::ALL.len());
    }
    #[test]
    fn every_page_keeps_its_own_layout() {
        let mut p = Prefs::default();
        for page in 0..4 {
            let others: Vec<Layout> = p.pages.to_vec();
            p.page = page;
            p.float(Side::Color, 5.0, 5.0);
            p.assign(Side::Stage, true, None);
            p.fold(Side::Stage);
            p.now().widths[0] = 301.0;
            for o in (0..4).filter(|o| *o != page) { assert_eq!(p.pages[o], others[o], "page {page} changed page {o}") }
        }
        let q: Prefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(q.pages, p.pages);
    }
    #[test]
    fn pages_are_added_copied_renamed_and_removed() {
        let mut p = Prefs::default();
        p.page = ANIMATE;
        p.now().bottom = 333.0;
        assert_eq!(p.copy_page(DRAW), 1);
        assert_eq!((p.page, p.cur().bottom, p.pages[1].name.as_str()), (3, 333.0, "Draw 2"), "the page on screen stays");
        let c = p.copy_page(1);
        assert_eq!(p.pages[c].name, "Draw 3");
        let i = p.add_page(Kind::Compositor);
        let v = p.add_page(Kind::Viewport);
        assert!(i == 6 && p.pages[i].kind.nodes() && !p.pages[v].kind.nodes());
        p.rename_page(i, "  Night  ");
        p.rename_page(i, "  ");
        assert_eq!(p.pages[i].name, "Night");
        // Saved and read again, any number of them.
        let text = serde_json::to_string(&p).unwrap();
        assert_eq!(Prefs::parse(&text).unwrap().pages, p.pages);
        assert!(serde_json::from_str::<serde_json::Value>(&text).unwrap().get("pages").is_none(), "older versions must not meet a list they refuse");
        p.reset_layout();
        assert_eq!((p.pages.len(), p.pages[i].name.as_str(), p.cur().bottom), (8, "Night", 532.0));
        p.remove_page(0);
        assert_eq!((p.page, p.cur().kind), (4 - 1, Kind::Animate));
        while p.pages.len() > 1 { assert!(p.remove_page(p.pages.len() - 1).is_some()); let _ = p.cur(); }
        assert!(p.remove_page(0).is_none(), "one page always stays");
        assert_eq!(Prefs::parse(&serde_json::to_string(&p).unwrap()).unwrap().pages, p.pages);
    }
    #[test]
    fn pages_change_places_and_the_one_on_screen_stays() {
        for page in 0..4 { for from in 0..4 { for to in 0..4 {
            let mut p = Prefs { page, ..Default::default() };
            let (shown, moved) = (p.cur().clone(), p.pages[from].clone());
            p.move_page(from, to);
            assert_eq!((p.cur(), &p.pages[to], p.pages.len()), (&shown, &moved, 4), "{page}: {from} to {to}");
        } } }
    }
    #[test]
    fn pages_hide_but_one_always_stays() {
        let mut p = Prefs::default();
        p.show_page(DRAW, false);
        assert_eq!((p.page, p.tabs()), (XSHEET, vec![1, 2, 3]));
        // Reached by its key, a hidden page has its button as long as it is on screen.
        p.page = DRAW;
        assert_eq!(p.tabs(), [0, 1, 2, 3]);
        let q = Prefs::parse(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!((q.page, q.tabs()), (XSHEET, vec![1, 2, 3]), "still hidden the next time");
        for i in 0..4 { p.show_page(i, false) }
        assert_eq!((p.page, p.tabs(), p.can_hide(3)), (3, vec![3], false));
        // The only page shown is deleted: another one shows.
        p.remove_page(3);
        assert_eq!((p.page, p.cur().hidden), (2, false));
        p.show_page(0, true);
        assert_eq!(p.tabs(), [0, 2]);
    }
    #[test]
    fn damaged_files_are_repaired() {
        let p = Prefs::parse(r#"{"version":4,"scale":99,"groups":[{"name":"Draw","visible":true,"tools":[["Brush",false],["Brush",true]]}],"pages":[{"left":["Color","Color"],"right":[],"heights":[0,0,0]},{},{},{}]}"#).unwrap();
        assert_eq!(p.scale, 2.0);
        assert_eq!(p.groups.iter().map(|g| g.tools.len()).sum::<usize>(), TOOLS.len());
        assert_eq!((p.list(false).len(), p.list(true).len()), (1, 0), "no doubles, and closed panels stay closed");
        assert!(p.cur().heights.iter().all(|h| *h > 0.0));
        assert_eq!(p.groups[0].tools[0], (Tool::Brush, false));
        assert_eq!(Prefs::parse(&serde_json::to_string(&p).unwrap()).unwrap(), p);
    }
    #[test]
    fn a_new_install_starts_with_the_chosen_pages_and_colour() {
        use Side::*;
        let mut p = Prefs::parse("{}").unwrap();
        assert_eq!((p.accent, &p.pages), ([63, 143, 134], &Prefs::default().pages));
        let shown = |l: &Layout| (l.left.clone(), l.right.clone(), l.dock.clone());
        assert_eq!(p.pages.iter().map(shown).collect::<Vec<_>>(), [
            (vec![Color, Brushes], vec![], vec![Timeline]),
            (vec![Color, Brushes], vec![Xsheet], vec![]),
            (vec![Stage, Properties], vec![], vec![Graph, Curve]),
            (vec![], vec![], vec![Timeline]),
        ]);
        // The canvas keeps room on a small screen as on a large one.
        for page in 0..4 {
            p.page = page;
            for (w, h) in [(1000.0, 650.0), (1366.0, 768.0), (2560.0, 1440.0)] {
                let free = crate::areas::plan(w, h, &p).free;
                assert!(free.width() >= 200.0 && free.height() >= 100.0, "page {page} at {w} x {h}: {free:?}");
            }
        }
    }
    #[test]
    fn older_layouts_are_carried_over() {
        let p = Prefs::parse(r#"{"scale":1.25,"left":["Node"],"right":["Curve"]}"#).unwrap();
        assert_eq!((p.list(false), p.list(true), p.scale), (&[Side::Color, Side::Brushes][..], &[][..], 1.25));
        let mut p = Prefs::parse(r#"{"version":2,"left":["Node"],"right":["Curve","Scene"],"widths":[300,310],"bottom":[1,2,3]}"#).unwrap();
        assert_eq!((p.list(false), p.list(true), p.cur().widths), (&[Side::Node][..], &[Side::Curve, Side::Scene][..], [300.0, 310.0]));
        assert_eq!(p.pages[COMPOSE], first_pages()[COMPOSE], "other pages start from their defaults");
        p.close(Side::Scene);
        assert_eq!(Prefs::parse(&serde_json::to_string(&p).unwrap()).unwrap(), p);
    }
    #[test]
    fn fixed_panels_of_older_files_become_movable_ones() {
        let p = Prefs::parse(r#"{"version":3,"xsheet_w":512,"pages":[{"left":["Node"],"right":[],"heights":[0.1,0.2,0.3,0.4,0.5,0.6,0.7],"bottom":200},{"left":["Color"],"right":[]},{},{}]}"#).unwrap();
        assert_eq!((p.list(false), p.docked(Zone::Bottom), p.cur().bottom), (&[Side::Node][..], &[Side::Timeline][..], 232.0));
        assert_eq!((p.cur().heights.len(), p.cur().heights[1]), (Side::ALL.len(), 0.2));
        assert_eq!((&p.pages[XSHEET].right, p.pages[XSHEET].widths[1], &p.pages[XSHEET].left), (&vec![Side::Xsheet], 512.0, &vec![Side::Color]));
        assert_eq!(p.pages[ANIMATE].dock, [Side::Timeline, Side::Graph]);
    }
    #[test]
    fn every_panel_goes_everywhere() {
        let mut p = Prefs::default();
        for s in Side::ALL {
            for (z, at) in [(Zone::Left, Place::Left), (Zone::Right, Place::Right), (Zone::Bottom, Place::Bottom)] { p.dock(s, z, None); assert_eq!(p.place(s), at) }
            p.float(s, 0.0, 0.0);
            assert_eq!(p.place(s), Place::Float);
            p.close(s);
            assert_eq!(p.place(s), Place::Closed);
        }
    }
    #[test]
    fn panels_float_dock_and_close() {
        let mut p = Prefs::default();
        p.float(Side::Curve, 10.0, 20.0);
        assert_eq!(p.place(Side::Curve), Place::Float);
        p.assign(Side::Curve, false, Some(Side::Brushes));
        assert_eq!((p.list(false), p.cur().floating.len()), (&[Side::Color, Side::Curve, Side::Brushes][..], 0));
        p.close(Side::Curve);
        assert_eq!(p.place(Side::Curve), Place::Closed);
    }
    #[test]
    fn scale_never_breaks_the_layout() {
        assert_eq!(effective_scale(1.25, [1600.0, 950.0], [1040.0, 660.0]), 1.25);
        assert!(effective_scale(2.0, [1600.0, 950.0], [1040.0, 660.0]) < 1.45);
    }
}

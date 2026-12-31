//! Application state, docking workspace, menus, shortcuts, undo and playback.
use crate::brush_engine::{Blend, Brush};
use crate::areas::Workspace;
use crate::brush_panel::{self, BrushUi};
use crate::canvas::{self, View};
use crate::icon_data as ic;
use crate::icons;
use crate::prefs::Prefs;
use crate::tools::{Opts, Tool};
use crate::curve_editor::CurveEd;
use crate::dialogs::{Purpose, Setup, Then};
use crate::media;
use crate::io::{ExportOptions, Job};
use crate::model::*;
use crate::node_editor::NodeEd;
use crate::panels::{self, PaletteUi};
use crate::timeline::{self, Sheet};
use crate::{brush_library, io, theme};
use eframe::egui::{self, Ui};
use std::path::PathBuf;

const UNDO_LIMIT: usize = 60;

/// Hold B or E: when the key went down, then, once it has been held a moment, the
/// pointer's place from which the size is set, where it was last, and the size.
pub struct Sizing { pub key: egui::Key, pub since: f64, pub on: bool, pub moved: bool, pub start: egui::Pos2, pub last: f32, pub drag: crate::tools::SizeDrag }

/// Settings a tool keeps for itself (on Vector and Toon Raster layers): switching tools and coming
/// back finds them as they were.
/// How much a light touch narrows and lightens an eraser whose tip has no pressure dynamics.
pub const ERASER_P_SIZE: f32 = 0.6;
pub const ERASER_P_FLOW: f32 = 0.5;
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ToolMem { pub size: f32, pub hardness: f32, pub smooth: f32, pub pressure: bool }
/// The eraser's own settings with brush presets (Raster and Toon Raster): it erases with the
/// preset's stamp, at its own size and strength. The brush keeps its own in its preset.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct EraserSet { pub size: f32, pub opacity: f32, pub hardness: f32, pub flow: f32, pub smoothing: f32 }
impl Default for EraserSet { fn default() -> Self { EraserSet { size: 30.0, opacity: 1.0, hardness: 0.9, flow: 1.0, smoothing: 0.0 } } }

/// Everything the panels edit.
pub struct Studio {
    pub project: Project,
    pub frame: usize,
    pub col: usize,
    pub obj: u32,
    pub tool: Tool,
    pub color: [u8; 4],
    pub style: usize,
    /// Level, style and its colour the colour wheel was last set from.
    style_seen: Option<(u32, usize, [u8; 4])>,
    /// The style each level was last used with, to come back to it.
    level_styles: std::collections::HashMap<u32, usize>,
    pub brushes: Vec<Brush>,
    /// The brush that paints, and the one the eraser uses.
    brush: usize,
    rubber: usize,
    /// Hold B or E and move the pointer left or right: brush sizing.
    pub sizing: Option<Sizing>,
    /// Each tool's own settings, and the tool whose settings `opt` holds now.
    pub tool_mem: std::collections::HashMap<Tool, ToolMem>,
    pub mem_tool: Tool,
    pub eraser: EraserSet,
    /// The eraser is in hand only while Ctrl is held: Ctrl let go, the brush comes back.
    pub ctrl_erase: bool,
    pub layer_size: Option<crate::dialogs::LayerSize>,
    pub opt: Opts,
    pub pal: PaletteUi,
    pub simulate_pressure: bool,
    pub create_in_hold: bool,
    pub playing: bool,
    pub loop_play: bool,
    pub ping_pong: bool,
    pub real_fps: f32,
    play_time: f32,
    /// Play was pressed since the last picture.
    just_played: bool,
    pub pie: crate::pies::State,
    play_back: bool,
    pub status: String,
    pub view: View,
    pub prefs: Prefs,
    pub show_prefs: bool,
    /// A shortcut is being typed in the preferences.
    pub prefs_capture: bool,
    /// Space the floating panels take around the main canvas: left, top, right, bottom.
    pub insets: [f32; 4],
    pub sheet: Sheet,
    pub curves: CurveEd,
    pub nodes: NodeEd,
    pub brush_ui: BrushUi,
    pub addons: crate::addons::Set,
    pub export: Option<ExportOptions>,
    /// Export settings last used, offered again next time.
    pub last_export: Option<ExportOptions>,
    /// The scene as the browser was given it to save.
    #[cfg(target_arch = "wasm32")]
    saving: Option<Project>,
    pub job: Option<Job>,
    /// How the last export ended, until its window is closed.
    pub exported: Option<Result<String, String>>,
    /// Modal overlays: document setup, unsaved changes, Apply Video.
    pub setup: Option<Setup>,
    pub ask: Option<Then>,
    /// What an imported scene had that could not be kept.
    pub left_out: Option<Vec<String>>,
    pub apply: Option<crate::dialogs::Apply>,
    pub apply_job: Option<crate::media::ApplyJob>,
    pub quit: bool,
    pub auto: crate::autosave::Autosave,
    /// The copies left by a crash are being offered.
    pub recover: bool,
    /// What Ctrl + R does again.
    pub again: crate::repeat::State,
    undo: Vec<Project>,
    redo: Vec<Project>,
    committed: Project,
    saved: Project,
    path: Option<PathBuf>,
}

impl Studio {
    pub fn new() -> Self {
        let project = Project::new();
        let brushes = brush_library::defaults();
        let find = |n: &str| brushes.iter().position(|b| b.name == n).unwrap_or(0);
        let brush = find("Studio Pen");
        Studio {
            obj: project.columns[0].obj, committed: project.clone(), saved: project.clone(), project, frame: 0, col: 0,
            tool: Tool::Brush, color: [0, 0, 0, 255], style: 0, style_seen: None, level_styles: Default::default(), brushes, brush, rubber: brush, sizing: None, tool_mem: Default::default(), mem_tool: Tool::Brush, eraser: EraserSet::default(), ctrl_erase: false, layer_size: None, opt: Opts::default(), pal: PaletteUi::default(), simulate_pressure: false, create_in_hold: false, playing: false, loop_play: true,
            ping_pong: false, real_fps: 0.0, play_time: 0.0, just_played: false, pie: Default::default(), play_back: false, status: String::new(), view: View::default(), prefs: Prefs::default(), show_prefs: false, prefs_capture: false, insets: [0.0; 4],
            sheet: Sheet::default(), curves: CurveEd::default(), nodes: NodeEd::default(), brush_ui: BrushUi::default(), addons: Default::default(),
            #[cfg(target_arch = "wasm32")]
            saving: None,
            export: None, last_export: None, job: None, exported: None, setup: None, ask: None, left_out: None, apply: None, apply_job: None, quit: false, auto: Default::default(), recover: false, again: Default::default(), undo: vec![], redo: vec![], path: None,
        }
    }

    pub fn active_kind(&self) -> Option<LevelKind> {
        self.project.columns.get(self.col).filter(|c| c.clip.is_none()).and_then(|c| self.project.levels.get(&c.level)).map(|l| l.kind)
    }
    /// The brush of the tool in hand: the eraser has one of its own.
    pub fn brush_index(&self) -> usize { (if self.tool == Tool::Eraser { self.rubber } else { self.brush }).min(self.brushes.len().saturating_sub(1)) }
    /// The tool the interface shows: Ctrl held with the brush erases, and the brush stays chosen.
    pub fn shown_tool(&self) -> Tool { if self.ctrl_erase && self.tool == Tool::Eraser { Tool::Brush } else { self.tool } }
    /// Draw a part of the interface for the tool it shows, with that tool's settings.
    pub fn as_shown<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let t = self.shown_tool();
        if t == self.tool { return f(self) }
        self.tool = t;
        self.settle_tool();
        let r = f(self);
        // Unless another tool was chosen there.
        if self.ctrl_erase && self.tool == t { self.tool = Tool::Eraser }
        self.settle_tool();
        r
    }
    /// The eraser's brush as it was left, until a scene brings its own.
    pub fn restore_eraser(&mut self) {
        if let Some(i) = self.brushes.iter().position(|b| b.name == self.prefs.eraser_brush) { self.rubber = i }
    }
    /// The eraser uses its brush's stamp, grain and texture, subtracting instead of painting.
    pub fn active_brush(&self) -> Brush {
        let mut b = self.brushes[self.brush_index()].clone();
        if self.tool == Tool::Eraser {
            // The eraser's own size and strength, with the preset's stamp or a plain round tip.
            let e = self.eraser;
            if !b.erase_own { b = Brush { name: b.name, hardness: e.hardness, ..Default::default() } }
            (b.size, b.opacity, b.flow, b.smoothing) = (e.size, e.opacity, e.flow, e.smoothing);
            b.blend = Blend::Erase;
            // A tip with no pressure dynamics of its own still answers the pen: a light touch
            // erases a narrower and fainter path.
            if b.p_size <= 0.0 && b.p_opacity <= 0.0 && b.p_flow <= 0.0 { (b.p_size, b.p_flow) = (ERASER_P_SIZE, ERASER_P_FLOW) }
        }
        b
    }
    /// Name of the brush that paints, whatever the tool in hand.
    pub fn brush_name(&self) -> String { self.brushes.get(self.brush).map_or(String::new(), |b| b.name.clone()) }
    /// Name of the eraser's brush.
    pub fn eraser_name(&self) -> String { self.brushes.get(self.rubber).map_or(String::new(), |b| b.name.clone()) }
    /// Ctrl + C, X and V, for the canvas or the frames; the curve editor sees to its own keys.
    pub fn copy_paste(&mut self, ctx: &egui::Context, copy: bool, cut: bool, paste: bool) {
        let st = self;
        let canvas = st.tool == Tool::Select && st.view.hover;
        // Over the layer list, whole layers; copied layers are pasted wherever the pointer is.
        if st.sheet.over_layers && (copy || cut) { return if cut { crate::repeat::run(st, "Cut layers", crate::layer_clip::cut) } else { crate::layer_clip::copy(st) } }
        if paste && st.sheet.last == timeline::Held::Layers { return crate::repeat::run(st, "Paste layers", crate::layer_clip::paste) }
        if canvas && (copy || cut) && canvas::has_selection(st) {
            if cut { canvas::cut(st) } else { canvas::copy(st) }
        } else if canvas && paste && st.sheet.last == timeline::Held::Canvas { canvas::paste_op(ctx, st) }
        // The curve editor owns the clipboard while it has selected keys.
        else if st.curves.sel.is_empty() {
            if cut { crate::repeat::run(st, "Cut frames", timeline::cut_key) } else if copy { timeline::copy_key(st) }
            if paste && st.sheet.last == timeline::Held::Cells { crate::repeat::run(st, "Paste frames", timeline::paste_key) }
        }
    }
    /// Remember the brush and the eraser's with this scene's file, so they come back with the
    /// file even when the scene is closed without saving.
    pub fn note_brush(&mut self) {
        let Some(p) = &self.path else { return };
        let names = [self.brush_name(), self.eraser_name()];
        for (l, name) in [&mut self.prefs.scene_brushes, &mut self.prefs.scene_erasers].into_iter().zip(names) {
            if l.first().is_some_and(|(q, n)| q == p && *n == name) { continue }
            l.retain(|(q, _)| q != p);
            l.insert(0, (p.clone(), name));
            l.truncate(crate::prefs::RECENT);
        }
    }
    /// Choose a brush: for the eraser when it is in hand, to paint otherwise.
    pub fn pick_brush(&mut self, i: usize) {
        if self.tool == Tool::Eraser {
            self.rubber = i;
            self.prefs.eraser_brush = self.brushes.get(i).map_or(String::new(), |b| b.name.clone());
        } else { self.brush = i }
        if let Some(k) = self.brushes.get(i).map(brush_panel::key) {
            let l = &mut self.prefs.brush_recent;
            l.retain(|x| *x != k);
            l.insert(0, k);
            l.truncate(crate::prefs::RECENT_BRUSHES);
        }
        if !matches!(self.tool, Tool::Brush | Tool::Eraser | Tool::Geometric) { self.tool = Tool::Brush }
        self.settle_tool();
    }
    pub fn add_brush(&mut self, b: Brush) {
        self.brushes.push(b);
        self.pick_brush(self.brushes.len() - 1);
        self.save_brushes();
    }
    pub fn remove_brush(&mut self, i: usize) {
        self.brushes.remove(i);
        let n = self.brushes.len();
        for b in [&mut self.brush, &mut self.rubber] { if *b > i || *b >= n { *b = b.saturating_sub(1) } }
        self.save_brushes();
    }
    pub fn save_brushes(&mut self) {
        if let Err(e) = brush_library::save(&self.brushes) { self.status = format!("Brushes not saved: {e}") }
    }
    /// Text is being typed or a modal transform is running: single-key shortcuts must wait.
    pub fn modal(&self) -> bool { self.view.text.is_some() || self.view.xform.is_some() || self.curves.modal() || self.pie.busy() || self.dialog() }
    /// A modal overlay is open.
    pub fn dialog(&self) -> bool { self.setup.is_some() || self.export.is_some() || self.job.is_some() || self.exported.is_some() || self.layer_size.is_some() || self.ask.is_some() || self.left_out.is_some() || self.apply.is_some() || self.apply_job.is_some() || self.recover }
    pub fn set_tool(&mut self, t: Tool) {
        if t.works_on(self.active_kind()) { self.tool = t; self.ctrl_erase = false }
        self.settle_tool();
    }
    /// Give the current tool its own settings back, keeping those of the one it replaced. Called
    /// on every switch, and each frame for anything that set the tool directly.
    pub fn settle_tool(&mut self) {
        if self.tool == self.mem_tool { return }
        let o = &mut self.opt;
        self.tool_mem.insert(self.mem_tool, ToolMem { size: o.size, hardness: o.hardness, smooth: o.smooth, pressure: o.pressure });
        match self.tool_mem.get(&self.tool) {
            Some(m) => (o.size, o.hardness, o.smooth, o.pressure) = (m.size, m.hardness, m.smooth, m.pressure),
            // A first eraser is larger than a pen line; other tools start from where things are.
            None if self.tool == Tool::Eraser => o.size = 20.0,
            None => {}
        }
        self.mem_tool = self.tool;
    }
    /// Styles of the active layer, as they are at the playhead.
    pub fn palette(&self) -> Vec<[u8; 4]> { self.project.column_colors(self.col, self.frame).into_owned() }
    pub fn palette_mut(&mut self) -> Option<&mut Vec<[u8; 4]>> {
        let level = self.project.columns.get(self.col)?.level;
        let l = self.project.levels.get_mut(&level)?;
        if l.palette.is_empty() { l.palette.push(crate::model::INK) }
        Some(&mut l.palette)
    }
    /// On a layer that draws with styles, the colour wheel shows the active style: whenever the
    /// layer, the style or that style's colour changes (another layer picked, undo, a style
    /// edited or removed), the colour follows. True when it had to.
    pub fn follow_style(&mut self) -> bool {
        let level = self.project.columns.get(self.col).map(|c| c.level);
        let (Some(level), Some(LevelKind::Vector | LevelKind::Toonz)) = (level, self.active_kind()) else { self.style_seen = None; return false };
        // Back on a layer: the style it was used with.
        if self.style_seen.is_none_or(|s| s.0 != level) { self.style = self.level_styles.get(&level).copied().unwrap_or(0) }
        let n = self.palette().len();
        if self.style >= n { self.style = n.saturating_sub(1) }
        self.level_styles.insert(level, self.style);
        let Some(c) = self.palette().get(self.style).copied() else { return false };
        let key = (level, self.style, c);
        if self.style_seen == Some(key) && self.color == c { return false }
        self.style_seen = Some(key);
        let changed = self.color != c;
        self.color = c;
        changed
    }
    pub fn pick_style(&mut self, i: usize) {
        self.style = i;
        if let Some(c) = self.project.columns.get(self.col) { self.level_styles.insert(c.level, i); }
        if let Some(c) = self.palette().get(i) { self.color = *c }
    }
    pub fn set_color(&mut self, c: [u8; 4]) {
        self.color = c;
        if matches!(self.active_kind(), Some(LevelKind::Vector | LevelKind::Toonz)) {
            self.palette_mut();
            self.project.paint_style(self.col, self.style, self.frame, c, self.prefs.auto_key);
        }
    }
    pub fn select_column(&mut self, c: usize) {
        if let Some(col) = self.project.columns.get(c) {
            if self.col != c { self.view.selected.clear() }
            self.col = c;
            self.obj = col.obj;
            self.nodes.ask = true;
            // Each layer has its own styles, and comes back on the one it was used with.
            self.style_seen = None;
            self.follow_style();
        }
    }
    /// A new layer goes just above the active layer (in its group), or just above the selected
    /// group (beside it). It starts on black.
    pub fn add_layer(&mut self, k: LevelKind) {
        let near = self.project.columns.get(self.col).map(|c| (c.obj, c.group));
        let c = self.project.add_column(k);
        self.project.columns[c].onion = self.prefs.onion_new_layers;
        let obj = self.project.columns[c].obj;
        if self.project.group(self.obj).is_some() {
            let g = self.obj;
            let at = self.project.top_of(g) + if self.project.members(g).is_empty() { 0 } else { 1 };
            let parent = self.project.group_of(g);
            self.project.arrange(&[obj], at, parent);
        } else if let Some((o, g)) = near {
            // Just above the active layer, in its group if it is in one.
            let at = self.project.column_of(o).map_or(0, |c| c + 1);
            self.project.arrange(&[obj], at, g);
        }
        self.select_column(self.project.column_of(obj).unwrap_or(0));
        self.pick_style(0);
        self.color = crate::model::INK;
    }
    pub fn select_group(&mut self, g: u32) {
        self.sheet.sel = None;
        self.sheet.layers.clear();
        self.obj = g;
        self.nodes.ask = true;
        // Drawing tools keep working on a layer of the group.
        let m = self.project.members(g);
        if !m.contains(&self.col) { if let Some(c) = m.last() { self.col = *c; self.view.selected.clear() } }
    }
    /// Group the selected layers, or make an empty group above the active one.
    pub fn new_group(&mut self, around: bool) {
        let mut objs = if around { timeline::selected_layers(self) } else { vec![] };
        if around && self.project.group(self.obj).is_some() { objs = vec![self.obj] }
        let above = if self.project.group(self.obj).is_some() { Some(self.obj) } else { self.project.columns.get(self.col).map(|c| c.obj) };
        let active = self.project.columns.get(self.col).map(|c| c.obj);
        let g = self.project.add_group(&objs, above);
        if let Some(c) = active.and_then(|o| self.project.column_of(o)) { self.col = c }
        self.select_group(g);
    }
    pub fn stop(&mut self) { self.playing = false }
    pub fn toggle_play(&mut self) {
        self.playing = !self.playing;
        fxlog!("play: {} at f{}", if self.playing { "START" } else { "STOP" }, self.frame);
        self.play_time = 0.0;
        self.play_back = false;
        self.just_played = self.playing;
        let (a, b) = self.project.play_range();
        if self.playing && (self.frame < a || self.frame >= b) { self.frame = a }
        if self.playing && a == b && self.project.len() > 1 { self.status = format!("The play range is only frame {}. Right-click the frame numbers for Auto range.", a + 1) }
    }
    fn advance(&mut self, dt: f32) {
        self.play_time += dt;
        let step = 1.0 / self.project.fps.max(1.0);
        let n = (self.play_time / step) as usize;
        if n == 0 { return }
        self.real_fps += (n.min(1) as f32 / self.play_time.max(1e-4) - self.real_fps) * 0.2;
        self.play_time -= n as f32 * step;
        let (a, b) = self.project.play_range();
        // Late frames are dropped, so timing stays right on heavy scenes. With effects, a frame
        // still being rendered is waited for instead: the first pass plays at the speed frames
        // load, every frame shown, and the next ones run at full speed.
        for _ in 0..n.min(b - a + 1) {
            let before = (self.frame, self.play_back);
            if self.play_back {
                if self.frame > a { self.frame -= 1 } else { self.play_back = false; self.frame = (a + 1).min(b) }
            } else if self.frame < b { self.frame += 1 }
            else if self.ping_pong { self.play_back = true; self.frame = b.saturating_sub(1).max(a) }
            else if self.loop_play { self.frame = a }
            else { fxlog!("play: end of range"); self.playing = false; return }
            if self.view.fx_live && self.view.fxc.loading() && !self.view.fxc.has(self.frame) {
                fxlog!("play: waits for f{}", self.frame);
                (self.frame, self.play_back) = before;
                self.play_time = 0.0;
                return;
            }
        }
    }
    /// Next or previous keyframe / drawing change of the active layer.
    pub fn jump(&mut self, fwd: bool) {
        let c = self.project.columns.get(self.col);
        let o = self.project.object(self.obj);
        let hit = |f: usize| c.is_some_and(|c| c.raw(f).is_some()) || o.is_some_and(|o| o.has_key(f as f32));
        let found = if fwd { (self.frame + 1..self.project.len().max(self.frame) + 1000).find(|f| hit(*f)) } else { (0..self.frame).rev().find(|f| hit(*f)) };
        if let Some(f) = found { self.frame = f }
    }

    // -------------------------------------------------------- undo

    /// A value tried without a key lasts as long as its frame is on screen. The copies compared
    /// with the scene follow, so that this is neither a change to save nor a step to undo.
    fn let_go(&mut self) {
        let f = Some(self.frame as f32);
        if self.project.let_go(f) == 0 { return }
        self.committed.let_go(f);
        self.saved.let_go(f);
        self.status = "No keyframe was added. Right click a value, then Insert keyframe, to keep it.".into();
    }
    /// The next state in a pile of undo or redo, without those that differ only by a value let go.
    fn step(pile: &mut Vec<Project>, now: &Project, frame: usize) -> Option<Project> {
        loop {
            let mut p = pile.pop()?;
            p.let_go(Some(frame as f32));
            if p != *now { return Some(p) }
        }
    }
    /// Any difference from the last committed state becomes one undo step once the pointer is up.
    /// Drawings are shared by reference, so a snapshot costs only what changed.
    fn commit(&mut self) {
        self.let_go();
        if self.project != self.committed {
            self.project.trim();
            self.undo.push(std::mem::replace(&mut self.committed, self.project.clone()));
            if self.undo.len() > UNDO_LIMIT { self.undo.remove(0); }
            self.redo.clear();
        }
    }
    /// Run an addon's script on the scene: one undo step, or no change at all when it fails.
    pub fn run_script(&mut self, s: &crate::script::Script, func: &str, g: &crate::script::Given) -> Result<Vec<String>, crate::script::Fault> {
        canvas::finish_text(self);
        canvas::drop_float(self);
        self.commit();
        let done = crate::script::run(s, func, &self.project, g)?;
        self.project = done.project;
        self.curves.sel.clear();
        self.sheet.keys.clear();
        self.commit();
        Ok(done.said)
    }
    fn restore(&mut self, p: Project) {
        self.committed = p.clone();
        self.project = p;
        self.col = self.col.min(self.project.columns.len().saturating_sub(1));
        if self.project.object(self.obj).is_none() {
            self.obj = self.project.columns.get(self.col).map_or(self.project.camera, |c| c.obj);
        }
        self.view.selected.clear();
        self.curves.sel.clear();
        self.sheet.sel = None;
        self.sheet.keys.clear();
        self.sheet.rename = None;
        self.view.xform = None;
        self.sheet.loop_open = None;
        let g = &self.project.graph;
        self.nodes.sel.retain(|n| g.node(*n).is_some());
    }
    /// Does what the fingers on the screen asked for.
    pub fn fingers(&mut self, ctx: &egui::Context, t: &mut crate::touch::Touches, pad: Option<crate::touch::Nav>) {
        use crate::touch::Said;
        match t.said() {
            // As with Ctrl + Z: not under a window that waits for an answer.
            Some(Said::Undo) if !self.modal() => self.undo(),
            Some(Said::Redo) if !self.modal() => self.redo(),
            Some(Said::LetGo) => self.drop_stroke(),
            _ => {}
        }
        (self.view.nav, self.view.fingers) = (t.nav().or(pad), t.several());
        // Lists and the Xsheet scroll with them; the views that zoom read `nav` instead.
        if let Some(n) = self.view.nav { ctx.input_mut(|i| i.smooth_scroll_delta = n.shift) } else if t.scroll() != egui::Vec2::ZERO { ctx.input_mut(|i| i.smooth_scroll_delta = t.scroll()) }
    }
    /// What the pointer was doing on the canvas is let go, as if it had not begun.
    pub fn drop_stroke(&mut self) {
        if !self.view.let_go_act() { return }
        if self.project != self.committed { let p = self.committed.clone(); self.restore(p) }
    }
    pub fn undo(&mut self) {
        canvas::finish_text(self);
        canvas::drop_float(self);
        self.commit();
        if let Some(p) = Self::step(&mut self.undo, &self.project, self.frame) { self.redo.push(self.project.clone()); self.restore(p) }
    }
    pub fn redo(&mut self) {
        canvas::finish_text(self);
        canvas::drop_float(self);
        self.commit();
        if let Some(p) = Self::step(&mut self.redo, &self.project, self.frame) { self.undo.push(self.project.clone()); self.restore(p) }
    }

    // -------------------------------------------------------- files

    fn replace(&mut self, p: Project, path: Option<PathBuf>) {
        self.auto.clear();
        timeline::new_scene(self);
        self.undo.clear();
        self.redo.clear();
        self.saved = p.clone();
        self.path = path;
        self.frame = 0;
        self.col = 0;
        self.obj = 0;
        self.playing = false;
        self.apply = None;
        self.curves = CurveEd::default();
        self.nodes = NodeEd::default();
        self.view.fit = true;
        self.view.pegs = Default::default();
        self.restore(p);
    }
    /// Nothing was drawn, changed or opened yet.
    pub fn untouched(&self) -> bool { self.path.is_none() && self.undo.is_empty() && self.project == self.saved }
    /// Go on with something that closes the scene, asking first when changes are unsaved.
    pub fn guard(&mut self, then: Then) {
        canvas::finish_text(self);
        canvas::drop_float(self);
        if self.project == self.saved { self.proceed(then) } else { self.ask = Some(then) }
    }
    pub fn proceed(&mut self, then: Then) {
        match then {
            Then::Quit => self.quit = true,
            Then::New => self.setup = Some(Setup::of(&self.project, Purpose::New)),
            Then::Open(Some(p)) => self.load(p),
            Then::Open(None) => crate::web::pick(self, &[("Scenes", &SCENES), ("AniNim", &crate::assoc::EXTENSIONS), ("Tahoma2D, OpenToonz", &[crate::toonz::EXTENSION]), ("Saved in a browser", &[crate::io::PACKED])], false, |st, l| if let Some(p) = l.into_iter().next() { st.load(p) }),
            Then::Recover(f) => self.open_copy(&f),
        }
    }
    /// Start on a new document, whose first layer is as the preferences say: at launch, for a new
    /// scene, and again when they change before anything is drawn.
    pub fn begin(&mut self, mut p: Project) {
        if let [c] = &p.columns[..] {
            if c.cells.is_empty() && p.levels.get(&c.level).is_some_and(|l| l.kind != self.prefs.layer_kind) {
                p.remove_column(0);
                p.add_column(self.prefs.layer_kind);
            }
        }
        for c in &mut p.columns { c.onion = self.prefs.onion_new_layers }
        self.replace(p, None);
    }
    pub fn create(&mut self, s: &Setup) {
        let mut p = Project::new();
        s.apply(&mut p);
        self.begin(p);
        self.view.tex.tints = self.prefs.onion_tints;
        self.create_in_hold = self.prefs.create_in_hold;
        self.default_fx();
    }
    /// Effects shown or hidden in a scene just opened or made, as the preferences say.
    pub fn default_fx(&mut self) {
        match self.prefs.fx_open { crate::prefs::FxOpen::AsLeft => {} crate::prefs::FxOpen::Shown => self.view.fx = true, crate::prefs::FxOpen::Hidden => self.view.fx = false }
    }
    pub fn load(&mut self, p: PathBuf) {
        if crate::toonz::is_scene(&p) { return self.load_toonz(&p) }
        match io::load(&p) {
            Ok(mut pr) => {
                pr.graph.sync_addons();
                let lost = media::relocate(&mut pr, &p);
                self.status = match lost.iter().next() { Some(f) => format!("{} linked file(s) not found, such as {}", lost.len(), f.display()), None => format!("Opened {}", p.display()) };
                // One made in a browser, or open in one, has no file to be written again.
                if crate::io::is_packed(&p) || cfg!(target_arch = "wasm32") {
                    self.replace(pr, None);
                    self.restore_scene();
                    if cfg!(not(target_arch = "wasm32")) { self.saved = Project::new() }
                } else {
                    self.prefs.remember(&p);
                    self.replace(pr, Some(p));
                    self.restore_scene();
                }
                self.setup = None;
            }
            Err(e) => self.status = format!("Could not open {}: {e}", p.display()),
        }
    }
    /// A scene of Tahoma2D or OpenToonz becomes a new one here, still to be saved: its own file is
    /// never written.
    fn load_toonz(&mut self, p: &std::path::Path) {
        match crate::toonz::load(p) {
            Ok((pr, left)) => {
                self.status = format!("Imported {}", p.display());
                self.replace(pr, None);
                // Not on disk as an AniNim scene: closing asks.
                self.saved = Project::new();
                self.view.tex.tints = self.prefs.onion_tints;
                self.create_in_hold = self.prefs.create_in_hold;
                self.default_fx();
                self.setup = None;
                if !left.is_empty() { self.left_out = Some(left) }
            }
            Err(e) => self.status = format!("Could not open {}: {e}", p.display()),
        }
    }
    /// Keep a copy aside when it is time to (see `autosave`). Returns the seconds after which this
    /// must be called again even if nothing happens until then.
    pub fn autosave(&mut self, now: f64, held: bool) -> Option<f64> {
        use crate::autosave::Next;
        if let Some(Err(e)) = self.auto.ended(now) { self.status = format!("Autosave failed: {e}") }
        if !self.prefs.autosave { return None }
        match self.auto.look(&self.project, &self.saved, now, self.prefs.autosave_minutes as f64 * 60.0) {
            Next::Nothing => None,
            Next::Wait(s) => Some(s),
            // Not in the middle of a stroke, which would stutter.
            Next::Copy if held => Some(0.5),
            Next::Copy => {
                let mut copy = self.project.clone();
                copy.scene = self.scene_state();
                if let Some(f) = self.view.float.clone() { canvas::lay_float(&mut copy, f) }
                if let Err(e) = self.auto.write(copy, self.project.clone(), self.path.clone(), now) { self.status = format!("Autosave failed: {e}") }
                Some(0.5)
            }
        }
    }
    /// Open a copy left by a crash, still to be saved. Save writes the scene's own file, unless
    /// that one was saved again since.
    fn open_copy(&mut self, f: &crate::autosave::Found) {
        match io::load(&f.file()) {
            Ok(mut p) => {
                p.graph.sync_addons();
                let own = f.path.clone().unwrap_or_else(|| f.file());
                media::relocate(&mut p, &own);
                let path = f.target();
                if path.is_none() && f.path.is_some() { p.name = format!("{} (recovered)", f.name) }
                self.replace(p, path);
                self.restore_scene();
                self.saved = Project::new();
                self.setup = None;
                self.status = format!("Recovered {}. Save it to keep it.", f.name);
                if let Err(e) = self.auto.adopt(f, self.project.clone()) { self.status = format!("Recovered, but its copy could not be kept: {e}") }
            }
            Err(e) => self.status = format!("Could not recover {}: {e}", f.name),
        }
    }
    /// Write how the scene is being looked at into the project, to be saved with it.
    pub fn keep_scene(&mut self) { self.project.scene = self.scene_state() }
    fn scene_state(&self) -> crate::model::SceneState {
        let v = &self.view;
        crate::model::SceneState {
            saved: true, frame: self.frame, col: self.col, onion: v.onion, marks: v.marks.iter().copied().collect(), pinned: v.onion_fixed.clone(),
            onion_opacity: v.onion_opacity, onion_levels: v.onion_levels.iter().map(|(k, o)| (*k, *o)).collect(), onion_exposed: v.onion_exposed, pegs: if self.prefs.peg.saved { v.pegs.shifts.clone() } else { vec![] }, tints: Some(v.tex.tints), grid: v.grid, safe: v.safe, light: v.light,
            camera_view: v.camera_view, fx: v.fx, create_in_hold: self.create_in_hold, brush: Some(self.brush_name()), eraser_brush: Some(self.eraser_name()), outside: v.outside,
        }
    }
    /// Look at an opened scene as it was saved; a scene from before this was kept takes the defaults.
    pub fn restore_scene(&mut self) {
        let s = self.project.scene.clone();
        // The brushes last used on this file on this computer, or those saved in it.
        let find = |l: &[(PathBuf, String)], saved: &Option<String>| {
            let kept = self.path.as_ref().and_then(|p| l.iter().find(|(q, _)| q == p)).map(|x| x.1.clone());
            kept.or(saved.clone()).and_then(|n| self.brushes.iter().position(|b| b.name == n))
        };
        let (brush, rubber) = (find(&self.prefs.scene_brushes, &s.brush), find(&self.prefs.scene_erasers, &s.eraser_brush));
        if let Some(i) = brush { self.brush = i }
        if let Some(i) = rubber { self.rubber = i }
        self.settle_tool();
        self.view.tex.tints = s.tints.filter(|_| s.saved).unwrap_or(self.prefs.onion_tints);
        self.create_in_hold = if s.saved { s.create_in_hold } else { self.prefs.create_in_hold };
        if s.saved { self.view.fx = s.fx }
        self.default_fx();
        if !s.saved { return }
        self.frame = s.frame.min(self.project.len() + 500);
        self.select_column(s.col.min(self.project.columns.len().saturating_sub(1)));
        let r = canvas::ONION_REACH;
        let v = &mut self.view;
        v.onion = s.onion;
        v.pegs.load(s.pegs, self.frame);
        v.marks = s.marks.into_iter().filter(|m| *m != 0 && m.abs() <= r).collect();
        v.onion_fixed = s.pinned.into_iter().filter(|f| *f < 100_000).collect();
        v.onion_opacity = if s.onion_opacity.is_finite() { s.onion_opacity.clamp(0.05, 1.0) } else { 0.35 };
        v.onion_levels = s.onion_levels.into_iter().filter(|(k, o)| *k != 0 && k.abs() <= r && o.is_finite()).map(|(k, o)| (k, o.clamp(0.0, 1.0))).collect();
        (v.onion_exposed, v.grid, v.safe, v.light, v.camera_view, v.outside) = (s.onion_exposed, s.grid, s.safe, s.light, s.camera_view, s.outside);
    }
    pub fn setup_document(&mut self) { self.setup = Some(Setup::of(&self.project, Purpose::Edit)) }
    pub fn new_scene(&mut self) { self.guard(Then::New) }
    pub fn ask_export(&mut self) {
        // The last settings of this session, for the scene as it is now.
        let mut o = self.last_export.clone().unwrap_or_else(|| ExportOptions::new(&self.project));
        if self.last_export.is_none() || o.path.as_os_str().is_empty() {
            let dir = self.path.as_ref().and_then(|p| p.parent().map(|d| d.to_path_buf())).or_else(|| std::env::current_dir().ok()).unwrap_or_default();
            o.path = dir.join(format!("{}.{}", self.project.name, o.format.ext()));
        }
        if self.last_export.is_none() { o.fps = self.project.fps }
        o.transparent |= self.project.background[3] == 0;
        self.export = Some(o);
    }
    pub fn open(&mut self) { self.guard(Then::Open(None)) }
    /// Returns whether the scene is now on disk.
    pub fn save(&mut self, ask: bool) -> bool {
        canvas::finish_text(self);
        canvas::drop_float(self);
        #[cfg(target_arch = "wasm32")]
        { let _ = ask; self.hand_over(); false }
        #[cfg(not(target_arch = "wasm32"))]
        self.write(ask)
    }
    /// The browser asks where the scene goes, and answers later.
    #[cfg(target_arch = "wasm32")]
    fn hand_over(&mut self) {
        self.keep_scene();
        self.project.trim();
        match io::pack(&self.project) {
            Ok(b) => { self.saving = Some(self.project.clone()); self.status = "Saving…".into(); crate::web::save(&format!("{}.{}.{}", self.project.name, crate::assoc::EXTENSIONS[0], io::PACKED), &b) }
            Err(e) => self.status = format!("Save failed: {e}"),
        }
    }
    #[cfg(target_arch = "wasm32")]
    pub fn saved_by_browser(&mut self, r: Result<(), String>) {
        let Some(p) = self.saving.take() else { return };
        match r {
            Ok(()) => {
                self.status = format!("Saved {}", p.name);
                self.saved = p;
                self.auto.clear();
                // What waited for it goes on.
                if let Some(then) = self.ask.take() { self.proceed(then) }
            }
            Err(e) => self.status = format!("Not saved: {e}"),
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn write(&mut self, ask: bool) -> bool {
        let path = match &self.path {
            Some(p) if !ask => p.clone(),
            // New scenes are .anm; an older .t2rs opened here is saved where it is.
            _ => match crate::web::FileDialog::new().add_filter("AniNim scene", &crate::assoc::EXTENSIONS[..1]).set_file_name(format!("{}.{}", self.project.name, crate::assoc::EXTENSIONS[0])).save_file() {
                Some(p) => p,
                None => return false,
            },
        };
        if let Some(n) = path.file_stem().and_then(|s| s.to_str()) { self.project.name = n.into() }
        self.keep_scene();
        self.project.trim();
        match io::save(&self.project, &path) {
            Ok(()) => { self.saved = self.project.clone(); self.auto.clear(); self.status = format!("Saved {}", path.display()); self.prefs.remember(&path); self.path = Some(path); true }
            Err(e) => { self.status = format!("Save failed: {e}"); false }
        }
    }
    pub fn import_dialog(&mut self) {
        let all: Vec<&str> = media::IMAGES.iter().chain(&media::VIDEOS).chain(&media::SOUNDS).copied().collect();
        crate::web::pick(self, &[("Images, video, sound", &all), ("Images", &media::IMAGES), ("Video", &media::VIDEOS), ("Sound", &media::SOUNDS)], true, |st, l| st.import(&l));
    }
    /// Images go into consecutive frames of a raster layer, videos on layers of their own, sounds
    /// on sound tracks. Everything starts at the playhead.
    pub fn import(&mut self, files: &[PathBuf]) {
        let (mut n, mut done) = (0, 0);
        for f in files {
            let name = f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let r = match media::kind_of(f) {
                media::Kind::Image => media::image(f).map(|pm| {
                    if self.active_kind() != Some(LevelKind::Raster) || n == 0 && self.project.frozen(self.col) {
                        self.add_layer(LevelKind::Raster);
                        let obj = self.obj;
                        if let Some(o) = self.project.object_mut(obj) { o.name = name.clone() }
                    }
                    self.place_image(&pm, self.frame + n);
                    n += 1;
                }),
                media::Kind::Video => media::probe(f).and_then(|i| {
                    if i.w == 0 || i.seconds <= 0.0 { return Err("no picture in this file".into()) }
                    let c = self.project.add_video(&name, media::Clip { path: f.clone(), start: self.frame, seconds: i.seconds, w: i.w, h: i.h });
                    self.select_column(c);
                    if i.audio { self.project.add_sound(&name, f.clone(), self.frame, i.seconds) }
                    Ok(())
                }),
                media::Kind::Sound => media::probe(f).and_then(|i| if i.audio { self.project.add_sound(&name, f.clone(), self.frame, i.seconds); Ok(()) } else { Err("no sound in this file".into()) }),
                media::Kind::Other => Err("this file type cannot be imported".into()),
            };
            match r { Ok(()) => done += 1, Err(e) => { self.status = format!("{}: {e}", f.display()); return } }
        }
        self.status = format!("{done} file(s) imported");
    }
    /// Centred, and reduced when larger than the document.
    fn place_image(&mut self, pm: &tiny_skia::Pixmap, frame: usize) {
        let col = self.col;
        self.project.new_drawing(col, frame);
        let Some(r) = self.project.drawing_mut(col, frame).and_then(|d| d.edit_raster()) else { return };
        let (w, h) = (pm.width() as f32, pm.height() as f32);
        let k = (r.w as f32 / w).min(r.h as f32 / h).min(1.0);
        let (x, y) = (((r.w as f32 - w * k) / 2.0).round(), ((r.h as f32 - h * k) / 2.0).round());
        let paint = tiny_skia::PixmapPaint { quality: if k < 1.0 { tiny_skia::FilterQuality::Bicubic } else { tiny_skia::FilterQuality::Nearest }, ..Default::default() };
        if let Some(mut dst) = tiny_skia::PixmapMut::from_bytes(r.px.edit(), r.w, r.h) { dst.draw_pixmap(0, 0, pm.as_ref(), &paint, tiny_skia::Transform::from_row(k, 0.0, 0.0, k, x, y), None) }
    }
}

/// Every kind of scene File > Open reads.
const SCENES: [&str; 3] = [crate::assoc::EXTENSIONS[0], crate::assoc::EXTENSIONS[1], crate::toonz::EXTENSION];

pub struct App { st: Studio, ws: Workspace, closing: bool, title: String, prefs_saved: Prefs, tap: crate::shortcuts::Tap, sound: media::Playback, dpi: crate::dpi::Steady, lifts: crate::tablet::Lifts, tablet: crate::tablet::Tablet, brushes_saved: Vec<crate::brush_engine::Brush>, brush_check: f64, icons_set: bool, touches: crate::touch::Touches, pad: crate::trackpad::Pad }

impl App {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        #[cfg(target_arch = "wasm32")]
        crate::web::start(&cc.egui_ctx);
        #[cfg(target_os = "macos")]
        crate::mac_touch::start(cc);
        #[cfg(target_os = "macos")]
        crate::mac_window::start(cc);
        #[cfg(any(windows, target_os = "linux"))]
        crate::trackpad::bin::start(&cc.egui_ctx);
        #[cfg(target_os = "linux")]
        crate::linux_pad::start(cc);
        crate::loading::place(cc);
        theme::apply(&cc.egui_ctx);
        let mut st = Studio::new();
        st.brushes = brush_library::load();
        st.prefs = Prefs::load();
        st.restore_eraser();
        // Effects on the graphics card the window draws with, when it has one.
        if let Some(rs) = cc.wgpu_render_state.as_ref().filter(|_| !cfg!(target_arch = "wasm32")) { crate::gpu_fx::install(rs.device.clone(), rs.queue.clone()); crate::gpu_view::install(rs) }
        crate::gpu_fx::set_enabled(st.prefs.gpu_effects);
        crate::addons::reload(&mut st);
        st.begin(Project::new());
        st.view.tex.tints = st.prefs.onion_tints;
        st.create_in_hold = st.prefs.create_in_hold;
        st.default_fx();
        // Scenes open here with a double click, with their icon.
        if st.prefs.associate { if let Err(e) = crate::assoc::register() { st.status = format!("Scene files not associated: {e}") } }
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        // A longer press is a right click, not a click as well.
        #[cfg(any(target_arch = "wasm32", target_os = "macos"))]
        cc.egui_ctx.options_mut(|o| o.input_options.max_click_duration = crate::touch::LONG - 0.05);
        st.status = match &cc.wgpu_render_state {
            Some(r) => { let i = r.adapter.get_info(); format!("{} ({:?})", i.name, i.backend) }
            None => "OpenGL".into(),
        };
        if let Some(p) = std::env::args_os().skip(1).map(PathBuf::from).find(|p| io::is_scene(p) || crate::toonz::is_scene(p)) {
            st.load(p);
        }
        if st.path.is_none() { st.setup = Some(Setup::of(&st.project, Purpose::Splash)) }
        if let Some(d) = crate::prefs::data_dir() { st.auto.start(d.join("autosave")) }
        st.recover = !st.auto.found.is_empty();
        App { prefs_saved: st.prefs.clone(), brushes_saved: st.brushes.clone(), brush_check: 0.0, icons_set: false, st, ws: Workspace::new(), closing: false, title: String::new(), tap: Default::default(), sound: Default::default(), dpi: Default::default(), lifts: Default::default(), tablet: Default::default(), touches: Default::default(), pad: Default::default() }
    }

    /// Clipboard: the canvas, the curve editor and the sheet each own it in turn.
    fn clipboard(&mut self, ctx: &egui::Context) {
        if self.st.style_clipboard(ctx) { return }
        if ctx.wants_keyboard_input() || self.st.modal() { return }
        let (c, x, v) = ctx.input(|i| (
            i.events.iter().any(|e| matches!(e, egui::Event::Copy)), i.events.iter().any(|e| matches!(e, egui::Event::Cut)),
            i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))),
        ));
        let st = &mut self.st;
        st.copy_paste(ctx, c, x, v);
        // The window only passes Ctrl + V on when the system's clipboard holds some text: without
        // this, copied frames could never be pasted.
        if std::mem::take(&mut st.sheet.copied) { ctx.copy_text("AniNim".into()) }
    }
}

/// File > Open recent: the scenes opened or saved lately, newest first. True once one is picked.
fn open_recent(ui: &mut Ui, st: &mut Studio) -> bool {
    let list: Vec<std::path::PathBuf> = st.prefs.recent.iter().filter(|p| p.exists()).cloned().collect();
    let mut pick = None;
    let mut clear = false;
    // Inside a menu, egui draws a submenu as text only: room is left for the icon, painted over it.
    let font = egui::TextStyle::Button.resolve(ui.style());
    let space = ui.fonts(|f| f.glyph_width(&font, ' ')).max(1.0);
    let room = " ".repeat(((17.0 + ui.spacing().icon_spacing.max(ui.spacing().item_spacing.x)) / space).ceil() as usize);
    let enabled = !list.is_empty();
    let r = ui.add_enabled_ui(enabled, |ui| ui.menu_button(format!("{room}Open recent"), |ui| {
        ui.set_min_width(260.0);
        for p in &list {
            let name = p.file_stem().map_or(String::new(), |n| n.to_string_lossy().to_string());
            if ui.add(icons::button(ui, &ic::FILE_FOLDER, &name).frame(false)).on_hover_text(p.display().to_string()).clicked() { pick = Some(p.clone()) }
        }
        ui.separator();
        if ui.add(icons::button(ui, &ic::X, "Clear the list").frame(false)).clicked() { clear = true }
    }).response).inner;
    let at = egui::pos2(r.rect.min.x + ui.spacing().button_padding.x + 8.5, r.rect.center().y);
    icons::paint(ui.painter(), at, 17.0, &ic::TIME, if enabled { theme::text() } else { theme::off() });
    if clear { st.prefs.recent.clear() }
    let done = pick.is_some() || clear;
    if let Some(p) = pick { st.guard(Then::Open(Some(p))) }
    done
}
pub(crate) fn menu(ui: &mut Ui, st: &mut Studio, reset: &mut bool) {
    ui.menu_button("File", |ui| {
        let mut done = true;
        let item = |ui: &mut Ui, i: &icons::Icon, t: &str| { icons::entry(ui, i, t).clicked() };
        if item(ui, &ic::FILE_NEW, "New") { st.new_scene() }
        else if item(ui, &ic::FILE_FOLDER, "Open…  (Ctrl O)") { st.open() }
        else if open_recent(ui, st) {}
        else if !st.auto.found.is_empty() && item(ui, &ic::FILE_REFRESH, "Recover unsaved work…") { st.recover = true }
        else if item(ui, &ic::FILE_TICK, "Save  (Ctrl S)") { st.save(false); }
        else if item(ui, &ic::FILE_TICK, "Save as…") { st.save(true); }
        else if item(ui, &ic::FILE_IMAGE, "Import media…") { st.import_dialog() }
        else if item(ui, &ic::RENDER_ANIMATION, "Export…") { st.ask_export() }
        else if item(ui, &ic::FILE_REFRESH, "Reset layout") { *reset = true }
        else if item(ui, &ic::QUIT, "Quit") { ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close) }
        else { done = false }
        if done { ui.close_menu() }
    });
    ui.menu_button("Edit", |ui| {
        if icons::entry(ui, &ic::LOOP_BACK, "Undo  (Ctrl Z)").clicked() { st.undo() }
        if icons::entry(ui, &ic::LOOP_FORWARDS, "Redo  (Ctrl Shift Z)").clicked() { st.redo() }
        let (label, any) = (crate::repeat::name(st).map_or("Repeat".into(), |n| format!("Repeat: {n}")), crate::repeat::name(st).is_some());
        if ui.add_enabled_ui(any, |ui| icons::entry(ui, &ic::FILE_REFRESH, &format!("{label}  (Ctrl R)"))).inner.clicked() { crate::repeat::again(st) }
        ui.separator();
        if icons::entry(ui, &ic::SCENE_DATA, "Setup Document…").clicked() { st.setup_document(); ui.close_menu() }
        if icons::entry(ui, &ic::PREFERENCES, "Preferences…  (Ctrl ,)").clicked() { st.show_prefs = true; ui.close_menu() }
    });
    ui.menu_button("Level", |ui| for (k, n) in [(LevelKind::Raster, "New raster level"), (LevelKind::Toonz, "New Toonz Raster level"), (LevelKind::Vector, "New Toonz Vector level")] {
        if k == LevelKind::Raster {
            let d = st.prefs.layer_kind;
            if icons::entry(ui, panels::level_icon(d), &format!("New layer ({})  (Alt N)", d.name())).on_hover_text(d.about()).clicked() { crate::repeat::add_layer(st, d); ui.close_menu() }
            ui.separator();
        }
        if icons::entry(ui, panels::level_icon(k), n).on_hover_text(k.about()).clicked() { crate::repeat::add_layer(st, k); ui.close_menu() }
        if k == LevelKind::Vector {
            ui.separator();
            if icons::entry(ui, &ic::IMAGE_DATA, "Layer aspect ratio…").clicked() { let c = st.col; crate::dialogs::ask_layer_size(st, c); ui.close_menu() }
            if icons::entry(ui, &ic::FILE_FOLDER, "New layer group").clicked() { crate::repeat::new_group(st, false); ui.close_menu() }
            if icons::entry(ui, &ic::FILE_FOLDER, "Group selected layers  (Ctrl G)").clicked() { crate::repeat::new_group(st, true); ui.close_menu() }
        }
    });
    ui.menu_button("Addons", |ui| crate::addons::menu(ui, st));
    ui.menu_button("Window", |ui| crate::areas::window_menu(ui, st));
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.dpi.hook(ctx, raw);
        #[cfg(target_os = "macos")]
        crate::mac_touch::hook(ctx, raw);
        #[cfg(target_os = "macos")]
        crate::mac_window::hook(ctx, raw);
        #[cfg(any(windows, target_os = "linux"))]
        crate::trackpad::bin::turn_on(self.st.prefs.trackpad);
        #[cfg(target_os = "linux")]
        crate::linux_pen::hook(ctx, raw);
        let told = crate::trackpad::told();
        if self.st.prefs.trackpad && !cfg!(target_arch = "wasm32") { self.pad.hook(raw, ctx.pointer_latest_pos(), ctx.options(|o| o.line_scroll_speed), self.st.prefs.zoom_speed, told) } else { self.pad = Default::default() }
        self.touches.hook(raw, self.lifts.waiting(), |p| crate::widgets::list_at(ctx, p));
        self.lifts.hook(raw)
    }
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        crate::loading::frame(ctx, frame);
        self.st.fingers(ctx, &mut self.touches, self.pad.nav());
        #[cfg(target_arch = "wasm32")]
        crate::web::arrived(&mut self.st);
        if let Some(s) = self.touches.wait(ctx.input(|i| i.time)) { ctx.request_repaint_after(std::time::Duration::from_secs_f64(s)) }
        if !self.icons_set { self.icons_set = true; crate::logo::set_window_icons(frame); crate::dpi::calm_moves(frame) }
        // Pen pressure from Wintab, for tablets whose driver does not use Windows Ink.
        self.tablet.follow(self.st.prefs.wintab, frame);
        self.st.view.wintab = self.tablet.poll();
        self.st.view.later_moves = self.lifts.moves();
        if self.lifts.waiting() { ctx.request_repaint() }
        self.st.view.wintab_found = self.tablet.open();
        // Its tilt, from either; a pen of Windows Ink without any says so.
        let lean = self.tablet.lean();
        if let Some(t) = crate::tablet::ink().or(lean.map(Some)) { self.st.view.tilt = t }
        if cfg!(target_os = "macos") && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Q)) { ctx.send_viewport_cmd(egui::ViewportCommand::Close) }
        if ctx.input(|i| i.viewport().close_requested()) && !self.closing {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.st.guard(Then::Quit);
        }
        if self.st.playing {
            // The time since the last picture belongs to the wait before Play, not to the playback:
            // counted, it would jump to the end of a short range at once.
            let first = std::mem::take(&mut self.st.just_played);
            let dt = if first { 0.0 } else { ctx.input(|i| i.unstable_dt).min(0.5) };
            self.st.advance(dt);
            // Set again by the viewer if it still shows composited frames.
            self.st.view.fx_live = false;
            ctx.request_repaint();
        }
        for f in ctx.input(|i| i.raw.dropped_files.clone()) {
            let Some(p) = f.path else { continue };
            let e = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if SCENES.contains(&&*e) { self.st.guard(Then::Open(Some(p))) } else if matches!(&*e, "abr" | "brush" | "brushset") { brush_panel::import(&mut self.st, &[p]) } else if crate::addons::is_addon(&p) { crate::addons::install(&mut self.st, &p) } else { self.st.import(&[p]) }
        }
        self.sound.follow(ctx, &self.st.project, self.st.frame, self.st.playing, !self.st.play_back);
        let z = ctx.zoom_factor();
        let native = ctx.screen_rect().size() * z;
        let want = crate::prefs::effective_scale(self.st.prefs.scale, [native.x, native.y], crate::areas::LEAST);
        // Never mid-gesture: the layout would move under the pointer. A scale held through a drag
        // across monitors is let go here, once the buttons are up.
        self.st.note_brush();
        let held = self.dpi.holding() || ctx.input(|i| i.pointer.any_down());
        if !held && (want - z).abs() > 0.004 { ctx.set_zoom_factor(want) }
        let mut reset = false;
        self.ws.show(ctx, &mut self.st, &mut |ui, st| menu(ui, st, &mut reset));
        if reset { self.ws = Workspace::new(); self.st.prefs.reset_layout(); self.st.view.fit = true }
        let title = format!("{}{} - AniNim", self.st.project.name, if self.st.project != self.st.saved { " *" } else { "" });
        if title != self.title { ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone())); self.title = title }
        if self.st.quit && !self.closing { self.closing = true; crate::place::remember(frame); ctx.send_viewport_cmd(egui::ViewportCommand::Close) }
        crate::addons::window(ctx, &mut self.st);
        if !ctx.input(|i| i.pointer.any_down()) { let shown = self.ws.on_addons(&self.st); crate::addons::follow(ctx, &mut self.st, shown) }
        timeline::loop_window(ctx, &mut self.st);
        panels::export_window(ctx, &mut self.st);
        crate::shortcuts::sizing(ctx, &mut self.st);
        crate::pies::window(ctx, &mut self.st);
        crate::pies::follow(ctx, &mut self.st, &mut self.ws);
        crate::shortcuts::handle(ctx, &mut self.st, &mut self.ws, &mut self.tap);
        self.sound.scrub(ctx, &self.st.project, self.st.frame, self.st.playing, self.st.prefs.scrub_sound);
        self.clipboard(ctx);
        let st = &self.st;
        let busy = ctx.input(|i| i.pointer.any_down()) || st.view.busy() || st.curves.busy() || st.nodes.busy() || ctx.wants_keyboard_input();
        self.st.let_go();
        if !busy { self.st.commit() }
        if !busy && self.st.prefs != self.prefs_saved {
            self.prefs_saved = self.st.prefs.clone();
            if let Err(e) = self.prefs_saved.save() { self.st.status = format!("Preferences not saved: {e}") }
        }
        // Brush settings changed in the Brush Engine or Tool Properties are kept for every
        // session, looked at once a second between gestures.
        let now = ctx.input(|i| i.time);
        if !busy && now - self.brush_check > 1.0 {
            self.brush_check = now;
            self.keep_brushes();
        }
        let held = ctx.input(|i| i.pointer.any_down());
        if let Some(s) = self.st.autosave(now, held) { ctx.request_repaint_after(std::time::Duration::from_secs_f64(s)) }
        #[cfg(target_os = "linux")]
        crate::linux_pen::cursor(ctx.output(|o| o.cursor_icon));
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) { self.keep_brushes(); self.st.auto.close() }
}
impl App {
    fn keep_brushes(&mut self) {
        if self.st.brushes == self.brushes_saved { return }
        self.brushes_saved = self.st.brushes.clone();
        self.st.save_brushes();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::areas::Editor;
    use crate::render::render_frame;
    use eframe::egui::{Key, Modifiers};
    /// A texture can be dropped in the very frame that draws it (a brush deleted, a selection put
    /// down). The painter must submit that frame first: freed before, as in the published
    /// egui-wgpu 0.29.1, the submission panics and the app closes.
    #[test]
    fn textures_are_freed_after_the_frame_that_draws_them() {
        let painter = include_str!("../vendor/egui-wgpu/src/winit.rs");
        let (sent, freed) = (painter.find(".submit(user_cmd_bufs").unwrap(), painter.find("renderer.free_texture(id)").unwrap());
        assert!(sent < freed && painter.matches("free_texture(id)").count() == 1);
        assert!(include_str!("../Cargo.toml").contains("egui-wgpu = { path = \"vendor/egui-wgpu\" }"));
    }
    /// Fingers on the canvas, as a Linux or a browser window gives them: no force.
    #[cfg(not(windows))]
    #[test]
    fn fingers_undo_redo_and_move_the_canvas() {
        use egui::{pos2, Event, TouchPhase::{self, *}};
        let (mut st, mut b) = (Studio::new(), Bench::new());
        let mut f = |st: &mut Studio, e: Vec<Event>| { b.frame(st, Editor::Viewport, e); if !st.view.gesture() { st.commit() } };
        let t = |id: u64, phase: TouchPhase, x: f32, y: f32| Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(id), phase, pos: pos2(x, y), force: None };
        for _ in 0..3 { f(&mut st, vec![]) }
        // A stroke of one finger.
        f(&mut st, vec![t(1, Start, 500.0, 400.0)]);
        for i in 1..20 { f(&mut st, vec![t(1, Move, 500.0 + 8.0 * i as f32, 400.0)]) }
        f(&mut st, vec![t(1, End, 652.0, 400.0)]);
        for _ in 0..4 { f(&mut st, vec![]) }
        let drawn = st.project.clone();
        assert!(drawn.drawing(0, 0).is_some() && st.undo.len() == 1, "one stroke, {} steps", st.undo.len());
        let tap = |st: &mut Studio, f: &mut dyn FnMut(&mut Studio, Vec<Event>), n: u64, gap: usize| {
            for i in 0..n { f(st, vec![t(i, Start, 500.0 + 60.0 * i as f32, 300.0)]); if i + 1 < n { for _ in 0..gap { f(st, vec![]) } } }
            for i in 0..n { f(st, vec![t(i, End, 500.0 + 60.0 * i as f32, 300.0)]) }
            for _ in 0..5 { f(st, vec![]) }
        };
        // Together, then with a second finger so late that a stroke had begun: no trace of it.
        for gap in [0, 12] {
            tap(&mut st, &mut f, 2, gap);
            assert!(st.project.drawing(0, 0).is_none() && st.undo.is_empty(), "undone, gap {gap}");
            tap(&mut st, &mut f, 3, 0);
            assert!(st.project == drawn && st.redo.is_empty(), "redone, gap {gap}");
        }
        // Two fingers: what is between them follows, and nothing is drawn.
        let (pan, zoom) = (st.view.pan, st.view.zoom);
        f(&mut st, vec![t(1, Start, 400.0, 300.0), t(2, Start, 600.0, 300.0)]);
        for i in 1..=40 { let i = i as f32; f(&mut st, vec![t(1, Move, 400.0 - i, 300.0 + 2.0 * i), t(2, Move, 600.0 + i, 300.0 + 2.0 * i)]) }
        assert!(st.view.zoom > zoom * 1.25 && st.view.pan.y > pan.y + 30.0 && st.view.rot == 0.0, "{} {:?}", st.view.zoom, st.view.pan);
        for i in 0..=60 { let (s, c) = (i as f32).to_radians().sin_cos(); f(&mut st, vec![t(1, Move, 500.0 - 140.0 * c, 380.0 - 140.0 * s), t(2, Move, 500.0 + 140.0 * c, 380.0 + 140.0 * s)]) }
        assert!((50.0..60.1).contains(&st.view.rot), "{}", st.view.rot);
        f(&mut st, vec![t(1, End, 0.0, 0.0), t(2, End, 0.0, 0.0)]);
        for _ in 0..4 { f(&mut st, vec![]) }
        assert!(st.project == drawn, "nothing drawn");
        // The point under the middle of the fingers stays there.
        let at = egui::vec2(120.0, -40.0);
        let of = |v: &canvas::View| { let (s, c) = v.rot.to_radians().sin_cos(); let d = (at - v.pan) / v.zoom; egui::vec2(d.x * c + d.y * s, d.y * c - d.x * s) };
        let before = of(&st.view);
        st.view.follow(&crate::touch::Nav { middle: Default::default(), shift: Default::default(), zoom: 1.7, turn: 0.6, fit: false }, at);
        assert!((of(&st.view) - before).length() < 0.01);
        // A quick pinch: upright, centred, all of it.
        f(&mut st, vec![t(1, Start, 400.0, 300.0), t(2, Start, 600.0, 300.0)]);
        for i in 1..=8 { let i = i as f32 * 9.0; f(&mut st, vec![t(1, Move, 400.0 + i, 300.0), t(2, Move, 600.0 - i, 300.0)]) }
        f(&mut st, vec![t(1, End, 472.0, 300.0), t(2, End, 528.0, 300.0)]);
        for _ in 0..25 { f(&mut st, vec![]) }
        assert!((st.view.zoom - zoom).abs() < 1e-4 && st.view.pan == pan && st.view.rot == 0.0 && st.project == drawn, "{} {:?}", st.view.zoom, st.view.pan);
    }
    #[cfg(not(windows))]
    #[test]
    fn two_fingers_move_and_zoom_every_view() {
        use egui::{pos2, vec2, Event, TouchPhase::{self, *}};
        let (mut st, mut b) = (Studio::new(), Bench::new());
        let t = |id: u64, phase: TouchPhase, x: f32, y: f32| Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(id), phase, pos: pos2(x, y), force: None };
        // Both fingers by the same way, or apart by `open` a side, in 40 frames.
        let slide = |b: &mut Bench, st: &mut Studio, tab: Editor, by: egui::Vec2, open: f32, frames: usize| {
            for _ in 0..3 { b.frame(st, tab, vec![]) }
            b.frame(st, tab, vec![t(1, Start, 700.0, 400.0), t(2, Start, 900.0, 400.0)]);
            for i in 1..=frames { let k = i as f32 / frames as f32; b.frame(st, tab, vec![t(1, Move, 700.0 + (by.x - open) * k, 400.0 + by.y * k), t(2, Move, 900.0 + (by.x + open) * k, 400.0 + by.y * k)]) }
            b.frame(st, tab, vec![t(1, End, 0.0, 0.0), t(2, End, 0.0, 0.0)]);
            for _ in 0..4 { b.frame(st, tab, vec![]) }
        };
        let near = |a: egui::Vec2, b: egui::Vec2| (a - b).length() < 20.0;
        // The compositor: moved as the fingers do, zoomed, whole again.
        slide(&mut b, &mut st, Editor::Nodes, vec2(0.0, 0.0), 0.0, 1);
        let (pan, zoom) = st.nodes.view();
        slide(&mut b, &mut st, Editor::Nodes, vec2(90.0, -60.0), 0.0, 40);
        let (moved, same) = st.nodes.view();
        assert!(near(moved - pan, vec2(90.0, -60.0)) && same == zoom, "{:?}", moved - pan);
        slide(&mut b, &mut st, Editor::Nodes, vec2(0.0, 0.0), 80.0, 40);
        assert!(st.nodes.view().1 > zoom * 1.3);
        slide(&mut b, &mut st, Editor::Nodes, vec2(0.0, 0.0), -70.0, 8);
        assert_eq!(st.nodes.view(), (pan, zoom), "whole again");
        // A quick finger links two nodes, landing and lifting a little beside the sockets.
        let merge = st.project.graph.nodes.iter().find(|n| n.kind == crate::node_fx::Kind::Merge).unwrap().id;
        let obj = st.obj;
        let blur = st.project.graph.add_fx(obj, crate::node_fx::Kind::Gaussian).unwrap();
        st.project.graph.unlink(|l| l.from == blur || l.to == blur);
        for _ in 0..3 { b.frame(&mut st, Editor::Nodes, vec![]) }
        let ends = crate::node_editor::ends_for_test(&st, blur, merge);
        let (a, z) = (ends.0 + vec2(13.0, 6.0), ends.1 + vec2(-14.0, 5.0));
        b.frame(&mut st, Editor::Nodes, vec![t(1, Start, a.x, a.y)]);
        for i in 1..=5 { let q = a + (z - a) * (i as f32 / 5.0); b.frame(&mut st, Editor::Nodes, vec![t(1, Move, q.x, q.y)]) }
        b.frame(&mut st, Editor::Nodes, vec![t(1, End, z.x, z.y)]);
        for _ in 0..5 { b.frame(&mut st, Editor::Nodes, vec![]) }
        assert!(st.project.graph.links.iter().any(|l| l.from == blur && l.to == merge), "linked by a finger");
        // So does a pen, wherever the nodes are in the panel, and let go beside them it does not.
        // As the window gives it: the touch, then the pointer it makes.
        let pen = |phase: TouchPhase, q: egui::Pos2, force: f32| {
            let press = |pressed| Event::PointerButton { pos: q, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            let mut v = vec![Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(7), phase, pos: q, force: Some(force) }];
            v.extend(match phase { Start => vec![Event::PointerMoved(q), press(true)], Move => vec![Event::PointerMoved(q)], _ => vec![press(false), Event::PointerGone] });
            v
        };
        for by in [vec2(-230.0, 90.0), vec2(230.0, -90.0)] {
            st.nodes.look(pan + by, zoom);
            for back in [false, true] {
                st.project.graph.unlink(|l| l.from == blur || l.to == blur);
                for _ in 0..3 { b.frame(&mut st, Editor::Nodes, vec![]) }
                let ends = crate::node_editor::ends_for_test(&st, blur, merge);
                let (a, z) = if back { (ends.0, ends.0 + vec2(0.0, -95.0)) } else { ends };
                b.frame(&mut st, Editor::Nodes, pen(Start, a, 0.3));
                for i in 1..=5 { b.frame(&mut st, Editor::Nodes, pen(Move, a + (z - a) * (i as f32 / 5.0), 0.4)) }
                b.frame(&mut st, Editor::Nodes, pen(End, z, 0.0));
                for _ in 0..5 { b.frame(&mut st, Editor::Nodes, vec![]) }
                assert_eq!(st.project.graph.links.iter().any(|l| l.from == blur && l.to == merge), !back, "linked by a pen, {by:?} {back}");
            }
        }
        // The Timeline: frames wider, and the one between the fingers stays there.
        slide(&mut b, &mut st, Editor::Timeline, vec2(0.0, 0.0), 0.0, 1);
        let (w, frame) = (st.sheet.cell_w, |st: &Studio, x: f32| (x - st.sheet.origin()) / st.sheet.cell_w);
        let at = frame(&st, 800.0);
        slide(&mut b, &mut st, Editor::Timeline, vec2(0.0, 0.0), 80.0, 40);
        assert!(st.sheet.cell_w > w * 1.3 && (frame(&st, 800.0) - at).abs() < 1.5, "{} {}", at, frame(&st, 800.0));
        let (w, x) = (st.sheet.cell_w, st.sheet.origin());
        slide(&mut b, &mut st, Editor::Timeline, vec2(-150.0, 0.0), 0.0, 40);
        assert!((st.sheet.origin() - x + 150.0).abs() < 20.0 && (st.sheet.cell_w - w).abs() < 0.01, "{}", st.sheet.origin() - x);
        // The Graph Editor.
        slide(&mut b, &mut st, Editor::Graph, vec2(0.0, 0.0), 0.0, 1);
        let (c, s) = (st.curves.center, st.curves.scale);
        slide(&mut b, &mut st, Editor::Graph, vec2(100.0, 50.0), 0.0, 40);
        let (c1, s1) = (st.curves.center, st.curves.scale);
        assert!(s == s1 && near(vec2((c.0 - c1.0) * s.0, (c1.1 - c.1) * s.1), vec2(100.0, 50.0)), "{c:?} {c1:?} {s:?}");
    }
    #[test]
    fn undo_redo_restores_pixels() {
        let mut st = Studio::new();
        st.project.width = 4;
        st.project.height = 4;
        st.project.ensure_drawing(0, 0, false);
        st.commit();
        let px = |st: &Studio| match st.project.drawing(0, 0) { Some(Drawing::Raster(r)) => r.px[0], _ => 255 };
        st.project.drawing_mut(0, 0).unwrap().edit_raster().unwrap().px[0] = 9;
        st.commit();
        st.undo();
        assert_eq!(px(&st), 0);
        st.redo();
        assert_eq!(px(&st), 9);
    }
    #[test]
    fn playback_wraps_and_ping_pongs() {
        let mut st = Studio::new();
        st.project.range = Some((2, 4));
        st.toggle_play();
        let seq = |st: &mut Studio| (0..5).map(|_| { st.advance(1.01 / 24.0); st.play_time = 0.0; st.frame }).collect::<Vec<_>>();
        assert_eq!(seq(&mut st), [3, 4, 2, 3, 4]);
        st.frame = 2;
        st.ping_pong = true;
        assert_eq!(seq(&mut st), [3, 4, 3, 2, 3]);
    }

    #[test]
    fn effects_open_as_the_preferences_say() {
        use crate::prefs::FxOpen::*;
        for (pref, saved, want) in [(AsLeft, true, true), (AsLeft, false, false), (Shown, false, true), (Hidden, true, false)] {
            let mut st = Studio::new();
            st.prefs.fx_open = pref;
            st.view.fx = saved;
            st.keep_scene();
            st.view.fx = !want;
            st.restore_scene();
            assert_eq!(st.view.fx, want, "{pref:?}, saved {saved}");
        }
        let mut st = Studio::new();
        st.prefs.fx_open = Hidden;
        let s = Setup::of(&st.project, Purpose::New);
        st.create(&s);
        assert!(!st.view.fx);
    }
    #[test]
    fn play_starts_at_the_start_of_a_short_range_and_runs_through_it() {
        let mut st = Studio::new();
        (st.project.width, st.project.height) = (8, 8);
        for f in 0..30 { st.project.new_drawing(0, f); }
        st.project.range = Some((4, 8));
        st.frame = 20;
        st.toggle_play();
        assert_eq!((st.frame, st.just_played), (4, true), "the wait before Play is not played");
        let seen: Vec<_> = (0..6).map(|_| { st.advance(1.01 / 24.0); st.play_time = 0.0; st.frame }).collect();
        assert_eq!(seen, [5, 6, 7, 8, 4, 5]);
        st.stop();
        st.project.range = Some((8, 8));
        st.toggle_play();
        assert!(st.status.contains("Auto range"), "a range of one frame says so");
    }

    // ------------------------------------------------ headless UI runs: real events, no GPU

    struct Bench { ctx: egui::Context, t: f64, mods: Modifiers, lifts: crate::tablet::Lifts, touches: crate::touch::Touches, pad: crate::trackpad::Pad }
    impl Bench {
        fn new() -> Self { let ctx = egui::Context::default(); theme::apply(&ctx); Bench { ctx, t: 0.0, mods: Modifiers::NONE, lifts: Default::default(), touches: Default::default(), pad: Default::default() } }
        fn frame(&mut self, st: &mut Studio, tab: Editor, events: Vec<egui::Event>) {
            self.t += 0.016;
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))),
                time: Some(self.t), events, modifiers: self.mods, ..Default::default()
            };
            // As the app does.
            self.pad.hook(&mut input, self.ctx.pointer_latest_pos(), 40.0, 1.0, Default::default());
            self.touches.hook(&mut input, self.lifts.waiting(), |p| crate::widgets::list_at(&self.ctx, p));
            self.lifts.hook(&mut input);
            st.view.later_moves = self.lifts.moves();
            let (touches, pad) = (&mut self.touches, self.pad.nav());
            let _ = self.ctx.run(input, |ctx| {
                st.fingers(ctx, touches, pad);
                egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| crate::areas::content(ui, tab, st));
                timeline::loop_window(ctx, st);
            });
            if self.lifts.waiting() { self.frame(st, tab, vec![]) }
        }
        fn drag(&mut self, st: &mut Studio, tab: Editor, a: (f32, f32), b: (f32, f32)) {
            let p = |t: f32| egui::pos2(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            self.frame(st, tab, vec![]);
            self.frame(st, tab, vec![egui::Event::PointerMoved(p(0.0))]);
            self.frame(st, tab, vec![button(p(0.0), true)]);
            for i in 1..=10 { self.frame(st, tab, vec![egui::Event::PointerMoved(p(i as f32 / 10.0))]) }
            self.frame(st, tab, vec![button(p(1.0), false)]);
            self.frame(st, tab, vec![]);
        }
        fn key(&mut self, st: &mut Studio, tab: Editor, at: (f32, f32), key: Key, modifiers: Modifiers) {
            self.frame(st, tab, vec![egui::Event::PointerMoved(egui::pos2(at.0, at.1))]);
            self.frame(st, tab, vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
            self.frame(st, tab, vec![]);
        }
    }
    fn inked(st: &Studio) -> usize {
        match st.project.drawing(st.col, st.frame) { Some(Drawing::Raster(r)) => r.px.full().chunks(4).filter(|p| p[3] > 0).count(), _ => 0 }
    }

    /// Two fingers on a trackpad move every view, a pinch zooms it, and the wheel of a mouse still zooms.
    #[test]
    fn a_trackpad_moves_and_zooms_every_panel() {
        let wheel = |unit, x, y, modifiers| egui::Event::MouseWheel { unit, delta: egui::vec2(x, y), modifiers };
        let two = |x, y| wheel(egui::MouseWheelUnit::Point, x, y, Modifiers::NONE);
        let at = egui::Event::PointerMoved(egui::pos2(700.0, 500.0));
        let go = |b: &mut Bench, st: &mut Studio, tab, e: Vec<egui::Event>| { for _ in 0..3 { b.frame(st, tab, vec![at.clone()]) } b.frame(st, tab, e); b.frame(st, tab, vec![]) };
        let (mut st, mut b) = (Studio::new(), Bench::new());
        go(&mut b, &mut st, Editor::Viewport, vec![]);
        let (pan, zoom) = (st.view.pan, st.view.zoom);
        go(&mut b, &mut st, Editor::Viewport, vec![two(30.0, -20.0)]);
        assert!((st.view.pan - pan - egui::vec2(30.0, -20.0)).length() < 0.01 && st.view.zoom == zoom, "{pan:?} {:?} {zoom} {}", st.view.pan, st.view.zoom);
        go(&mut b, &mut st, Editor::Viewport, vec![egui::Event::Zoom(1.5)]);
        assert!((st.view.zoom / zoom - 1.5).abs() < 0.01);
        go(&mut b, &mut st, Editor::Viewport, vec![wheel(egui::MouseWheelUnit::Point, 50.0, 0.0, Modifiers::ALT)]);
        assert!(st.view.rot > 5.0);
        let zoom = st.view.zoom;
        b.t += 1.0;
        go(&mut b, &mut st, Editor::Viewport, vec![wheel(egui::MouseWheelUnit::Line, 0.0, 2.0, Modifiers::NONE)]);
        assert!(st.view.zoom > zoom, "the wheel of a mouse");
        // The Graph Editor.
        st.project.objects[1].channels[0].set_key(0.0, 0.0);
        st.project.objects[1].channels[0].set_key(20.0, 80.0);
        go(&mut b, &mut st, Editor::Graph, vec![]);
        for _ in 0..90 { b.frame(&mut st, Editor::Graph, vec![]) }
        let (c, s) = st.curves.view();
        go(&mut b, &mut st, Editor::Graph, vec![two(40.0, 0.0)]);
        let v = st.curves.view();
        assert!((c.0 - v.0.0 - 40.0 / s.0).abs() < 1e-2 && v.1 == s, "{c:?} {v:?}");
        go(&mut b, &mut st, Editor::Graph, vec![egui::Event::Zoom(2.0)]);
        assert!((st.curves.view().1.0 / s.0 - 2.0).abs() < 1e-2);
        // The nodes.
        go(&mut b, &mut st, Editor::Nodes, vec![]);
        for _ in 0..90 { b.frame(&mut st, Editor::Nodes, vec![]) }
        let (pan, zoom) = (st.nodes.pan, st.nodes.zoom);
        go(&mut b, &mut st, Editor::Nodes, vec![two(-25.0, 15.0)]);
        assert!((st.nodes.pan - pan - egui::vec2(-25.0, 15.0)).length() < 0.01);
        go(&mut b, &mut st, Editor::Nodes, vec![egui::Event::Zoom(1.2)]);
        assert!((st.nodes.zoom / zoom - 1.2).abs() < 0.01);
        // The frames of the Timeline and of the Xsheet.
        for tab in [Editor::Timeline, Editor::Xsheet] {
            st.sheet.cell_w = 16.0;
            go(&mut b, &mut st, tab, vec![]);
            go(&mut b, &mut st, tab, vec![egui::Event::Zoom(1.4)]);
            assert!((st.sheet.cell_w / 16.0 - 1.4).abs() < 0.02, "{tab:?} {}", st.sheet.cell_w);
        }
    }
    #[test]
    fn text_is_painted_on_a_raster_layer() {
        let (mut st, mut b) = (Studio::new(), Bench::new());
        st.tool = crate::tools::Tool::Type;
        b.drag(&mut st, Editor::Viewport, (500.0, 400.0), (500.0, 400.0));
        b.frame(&mut st, Editor::Viewport, vec![egui::Event::Text("Hi".into())]);
        b.key(&mut st, Editor::Viewport, (900.0, 600.0), Key::Escape, Modifiers::NONE);
        assert!(!st.modal() && inked(&st) > 1000, "{}", inked(&st));
    }
    #[test]
    fn pen_drag_draws_and_undoes() {
        let (mut st, mut b) = (Studio::new(), Bench::new());
        b.drag(&mut st, Editor::Viewport, (400.0, 400.0), (800.0, 450.0));
        assert!(inked(&st) > 500, "{}", inked(&st));
        st.commit();
        st.undo();
        assert_eq!(inked(&st), 0);
    }
    #[test]
    fn drawing_works_with_fx_active() {
        let (mut st, mut b) = (Studio::new(), Bench::new());
        (st.project.width, st.project.height) = (320, 180);
        st.project.graph.add_fx(st.obj, crate::node_fx::Kind::Glow);
        b.drag(&mut st, Editor::Viewport, (500.0, 400.0), (700.0, 420.0));
        assert!(inked(&st) > 50);
    }
    #[test]
    fn animate_drag_sets_keys() {
        for auto in [true, false] {
            let (mut st, mut b) = (Studio::new(), Bench::new());
            st.prefs.auto_key = auto;
            st.tool = Tool::Animate;
            b.drag(&mut st, Editor::Viewport, (400.0, 400.0), (500.0, 400.0));
            let o = st.project.object(st.obj).unwrap();
            assert!(o.channels[POS_X].eval(0.0) > 50.0 && o.channels[POS_X].keys.len() == auto as usize, "a key only with automatic keys");
        }
    }
    #[test]
    fn a_value_tried_without_a_key_goes_with_its_frame() {
        let mut st = Studio::new();
        assert!(!st.prefs.auto_key, "off from the start");
        let o = st.obj;
        let x = |st: &Studio, f: f32| st.project.object(o).unwrap().channels[POS_X].eval(f);
        let n = |st: &Studio| st.project.object(o).unwrap().channels[POS_X].keys.len();
        let put = |st: &mut Studio, v: f32| { let (f, a) = (st.frame as f32, st.prefs.auto_key); st.project.object_mut(o).unwrap().channels[POS_X].put(f, v, a) };
        put(&mut st, 5.0);
        assert_eq!((n(&st), x(&st, 9.0)), (0, 5.0), "not animated: the value of the whole shot");
        for (f, v) in [(0.0, 0.0), (10.0, 100.0)] { st.project.object_mut(o).unwrap().channels[POS_X].set_key(f, v); }
        st.commit();
        st.saved = st.project.clone();
        // On a keyframe: its value.
        st.frame = 10;
        put(&mut st, 80.0);
        assert_eq!((n(&st), x(&st, 10.0)), (2, 80.0));
        st.commit();
        st.saved = st.project.clone();
        // Between two: seen there only, one step of undo.
        st.frame = 5;
        put(&mut st, 7.0);
        st.commit();
        assert!(n(&st) == 2 && x(&st, 5.0) == 7.0 && x(&st, 6.0) > 40.0);
        st.undo();
        assert!((x(&st, 5.0) - 40.0).abs() < 1.0);
        st.redo();
        assert_eq!(x(&st, 5.0), 7.0);
        // Another frame: gone, nothing to save, and undo goes back to what came before it.
        st.frame = 6;
        st.commit();
        assert!((x(&st, 5.0) - 40.0).abs() < 1.0 && st.project == st.saved);
        st.undo();
        assert_eq!(x(&st, 10.0), 100.0, "the change of the keyframe is what undo takes back");
        st.redo();
        assert_eq!(x(&st, 10.0), 80.0);
        // Kept with a key.
        put(&mut st, 9.0);
        st.project.object_mut(o).unwrap().channels[POS_X].key_here(6.0);
        st.frame = 0;
        st.commit();
        assert!(n(&st) == 3 && (x(&st, 6.0) - 9.0).abs() < 0.01);
        // Held two frames at a time, it still shows on the second one.
        let c = &mut st.project.object_mut(o).unwrap().channels[POS_X];
        c.step = 2.0;
        c.put(5.0, 33.0, false);
        assert_eq!((c.eval(5.0), c.base(5.0)), (33.0, 33.0));
        // Automatic keys, as before.
        c.put(3.0, 50.0, true);
        assert_eq!(c.keys.len(), 4);
    }
    #[test]
    fn a_right_click_on_a_value_of_the_panel_keys_it() {
        let ctx = egui::Context::default();
        let mut c = crate::curve::Channel::new("Blur", [0; 3], 10.0, 0.0, 100.0);
        let mut t = 0.0;
        let mut run = |c: &mut crate::curve::Channel, events: Vec<egui::Event>| {
            t += 0.1;
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 500.0))), time: Some(t), events, ..Default::default() };
            let _ = ctx.run(input, |ctx| { egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| { ui.set_width(300.0); timeline::channel_row(ui, c, 3.0, false) }); });
        };
        let click = |pos, button, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
        let mut press = |c: &mut crate::curve::Channel, x: f32, y: f32, b: egui::PointerButton| {
            let q = egui::pos2(x, y);
            run(c, vec![egui::Event::PointerMoved(q)]);
            run(c, vec![click(q, b, true)]);
            run(c, vec![click(q, b, false)]);
            for _ in 0..3 { run(c, vec![]) }
        };
        press(&mut c, 300.0, 34.0, egui::PointerButton::Primary);
        assert!(c.keys.is_empty() && (c.default - 50.0).abs() < 3.0, "the slider changes the value alone: {}", c.default);
        let v = c.default;
        // On the name, then the first line of the menu.
        press(&mut c, 20.0, 12.0, egui::PointerButton::Secondary);
        press(&mut c, 60.0, 30.0, egui::PointerButton::Primary);
        assert!(c.keys.len() == 1 && c.keys[0].frame == 3.0 && c.keys[0].value == v, "{:?}", c.keys);
    }
    #[test]
    fn parenting_without_automatic_keys_moves_the_whole_curve() {
        for auto in [true, false] {
            let mut p = Project::new();
            let (a, b) = (p.columns[0].obj, { let c = p.add_column(LevelKind::Raster); p.columns[c].obj });
            p.object_mut(a).unwrap().channels[POS_X].default = 30.0;
            for (f, v) in [(0.0, 0.0), (10.0, 100.0)] { p.object_mut(b).unwrap().channels[POS_X].set_key(f, v); }
            let was = [0.0, 5.0, 10.0].map(|f| crate::rig::joint(&p, b, f).0);
            assert!(crate::rig::parent_keep(&mut p, b, Some(a), 5.0, auto));
            let now = [0.0, 5.0, 10.0].map(|f| crate::rig::joint(&p, b, f).0);
            assert!((was[1] - now[1]).abs() < 0.01);
            assert_eq!(p.object(b).unwrap().channels[POS_X].keys.len(), if auto { 3 } else { 2 });
            if !auto { assert!(was.iter().zip(now).all(|(a, b)| (a - b).abs() < 0.01), "{was:?} {now:?}") }
        }
    }
    #[test]
    fn timeline_drag_selects_frames_then_loops() {
        for (tab, a, z) in [(Editor::Timeline, (400.0, 52.0), (400.0 + 16.0 * 3.0, 52.0)), (Editor::Xsheet, (100.0, 114.0), (100.0, 114.0 + 25.6 * 3.0))] {
            let (mut st, mut b) = (Studio::new(), Bench::new());
            b.drag(&mut st, tab, a, z);
            let s = st.sheet.sel.unwrap_or_else(|| panic!("no selection in {tab:?}"));
            assert_eq!(s.b - s.a, 3, "{tab:?}");
            timeline::make_loop(&mut st);
            for _ in 0..3 { b.frame(&mut st, tab, vec![]) }
            assert_eq!(st.project.columns[0].loops[0].len(), 4);
        }
    }
    #[test]
    fn selections_span_several_layers_in_both_sheets() {
        for (tab, a, step) in [(Editor::Timeline, (400.0, 52.0), (16.0 * 2.0, 8.0)), (Editor::Xsheet, (100.0, 114.0), (8.0, 25.6 * 2.0))] {
            let (mut st, mut b) = (Studio::new(), Bench::new());
            (st.project.width, st.project.height) = (8, 8);
            for _ in 0..2 { st.add_layer(LevelKind::Raster) }
            for c in 0..3 { for f in 0..6 { st.project.new_drawing(c, f); } }
            let cells = |st: &Studio| st.project.columns.iter().map(|c| (0..6).map(|f| c.cells.get(f).copied().flatten()).collect::<Vec<_>>()).collect::<Vec<_>>();
            let before = cells(&st);
            // Across layers: drag on until the pointer reaches another layer, three frames long.
            let mut found = None;
            for k in 1..40 {
                st.sheet.sel = None;
                let z = (a.0 + step.0 + if tab == Editor::Xsheet { k as f32 * 8.0 } else { 0.0 }, a.1 + step.1 + if tab == Editor::Timeline { k as f32 * 8.0 } else { 0.0 });
                b.drag(&mut st, tab, a, z);
                if let Some(s) = st.sheet.sel.filter(|s| s.cols().count() == 2) { found = Some(s); break }
            }
            let s = found.unwrap_or_else(|| panic!("{tab:?}: no selection over two layers"));
            assert_eq!(s.b - s.a, 2, "{tab:?}: frames as well as layers");
            let (cols, frames): (Vec<usize>, Vec<usize>) = (s.cols().collect(), (s.a..=s.b).collect());
            // Copy, clear and paste work on every layer of the selection.
            timeline::copy(&mut st);
            timeline::delete_selection(&mut st);
            let cleared = cells(&st);
            for c in 0..3 {
                for f in 0..6 {
                    let inside = cols.contains(&c) && frames.contains(&f);
                    assert_eq!(cleared[c][f].is_none(), inside, "{tab:?}: layer {c} frame {f}");
                }
            }
            timeline::paste(&mut st);
            let back = cells(&st);
            for c in &cols { for f in &frames { assert_eq!(back[*c][*f], before[*c][*f], "{tab:?}: pasted back into layer {c} at {f}") } }
            assert_eq!(st.sheet.sel.map(|s| s.cols().count()), Some(2), "the selection still spans both");
            // Bulk exposure tools apply to each layer: reversing both.
            st.sheet.sel = Some(timeline::Sel { col: cols[0], to: cols[1], a: 0, b: 2 });
            let pre = cells(&st);
            timeline::reverse(&mut st);
            let post = cells(&st);
            for c in &cols { assert_eq!(post[*c][0], pre[*c][2], "{tab:?}: layer {c} reversed") }
        }
    }
    /// Opened from the File menu: a new scene, to be saved, and the list of what is missing.
    #[test]
    fn an_imported_scene_is_a_new_one() {
        use crate::toonz::tests::{column, project, scene};
        let f = project("open", &scene(&column(20, "<cell> 0 1 <level id='2'/>0001 0 </cell>"), "", ""));
        let mut st = Studio::new();
        st.load(f.clone());
        assert!(st.path.is_none() && st.project != st.saved && st.project.name == "My scene");
        assert!(st.left_out.as_ref().is_some_and(|l| l.len() == 1) && st.dialog());
        assert_eq!(st.project.columns[0].cell(5), Some(1));
        // It goes through a file of ours unchanged.
        let own = f.with_extension("anm");
        io::save(&st.project, &own).unwrap();
        assert!(io::load(&own).unwrap().columns == st.project.columns);
        std::fs::remove_dir_all(f.ancestors().nth(3).unwrap()).unwrap();
        st.load(f);
        assert!(st.status.starts_with("Could not open"));
    }
    /// Frames copied with the keyboard: the system's clipboard must get some text, or the window
    /// never passes Ctrl + V on.
    #[test]
    fn the_keyboard_copies_and_pastes_frames() {
        let ctx = egui::Context::default();
        let mut st = Studio::new();
        for f in 0..3 { st.project.new_drawing(0, f); }
        let seq = |st: &Studio| (0..st.project.columns[0].len()).map(|f| st.project.columns[0].cell(f).unwrap_or(0)).collect::<Vec<_>>();
        // The Select tool over the canvas, with nothing selected there, does not get in the way.
        (st.tool, st.view.hover) = (Tool::Select, true);
        st.sheet.sel = Some(timeline::Sel { col: 0, to: 0, a: 0, b: 1 });
        st.copy_paste(&ctx, true, false, false);
        assert!(st.sheet.copied);
        (st.sheet.sel, st.frame) = (None, 2);
        st.copy_paste(&ctx, false, false, true);
        assert_eq!(seq(&st), [1, 2, 1, 2, 3]);
        st.copy_paste(&ctx, false, true, false);
        assert_eq!(seq(&st), [1, 2, 3], "what was pasted was selected, and is cut");
    }
    #[test]
    fn curve_editor_drags_a_key() {
        let (mut st, mut b) = (Studio::new(), Bench::new());
        let c = (crate::curve_editor::Owner::Object(st.obj), 0);
        let ch = crate::curve_editor::channel_mut(&mut st, c).unwrap();
        ch.set_key(0.0, 0.0);
        ch.set_key(20.0, 100.0);
        // Home frames the keys symmetrically: find the second key by scanning, like a user would aim.
        let before = crate::curve_editor::channel(&st, c).unwrap().keys.clone();
        'scan: for y in (30..780).step_by(8) {
            for x in (240..1190).step_by(8) {
                b.drag(&mut st, Editor::Graph, (x as f32, y as f32), (x as f32 - 40.0, y as f32 + 30.0));
                if crate::curve_editor::channel(&st, c).unwrap().keys != before { break 'scan }
            }
        }
        assert_ne!(crate::curve_editor::channel(&st, c).unwrap().keys, before);
    }
    #[test]
    fn shift_a_adds_a_searched_node() {
        let (mut st, mut b) = (Studio::new(), Bench::new());
        let n = st.project.graph.nodes.len();
        b.key(&mut st, Editor::Nodes, (300.0, 700.0), Key::A, Modifiers::SHIFT);
        b.frame(&mut st, Editor::Nodes, vec![egui::Event::Text("pixel".into())]);
        b.key(&mut st, Editor::Nodes, (300.0, 700.0), Key::Enter, Modifiers::NONE);
        assert_eq!(st.project.graph.nodes.len(), n + 1);
        assert_eq!(st.project.graph.nodes.last().unwrap().kind, crate::node_fx::Kind::Pixelate);
    }
    #[test]
    fn every_panel_renders_a_full_scene() {
        let (mut st, mut b) = (demo(), Bench::new());
        for tab in Editor::ALL {
            st.curves.active = Some((crate::curve_editor::Owner::Object(st.obj), 0));
            for _ in 0..3 { b.frame(&mut st, tab, vec![]) }
        }
        st.brushes[0].name = "x".into();
        st.project.remove_column(1);
        st.col = 5; // stale selection must not panic
        for tab in Editor::ALL { for _ in 0..2 { b.frame(&mut st, tab, vec![]) } }
    }

    #[test]
    fn idle_and_hover_never_move_the_playhead() {
        let (mut st, mut b) = (demo(), Bench::new());
        for tab in Editor::ALL {
            for i in 0..60 { b.frame(&mut st, tab, vec![egui::Event::PointerMoved(egui::pos2(20.0 * i as f32, 13.0 * i as f32))]) }
            assert_eq!((st.frame, st.playing), (0, false), "{tab:?}");
        }
    }

    // ---- every tool driven by real pointer events. The viewport is 1200 x 800.

    fn view(kind: LevelKind, tool: Tool) -> (Studio, Bench) {
        let mut st = Studio::new();
        (st.project.width, st.project.height) = (800, 400);
        st.project.remove_column(0);
        st.add_layer(kind);
        st.tool = tool;
        st.view.freeze();
        st.opt.pressure = false;
        (st, Bench::new())
    }
    /// Stage → screen at zoom 1.
    fn at(x: f32, y: f32) -> (f32, f32) { (600.0 + x, 400.0 + y) }
    impl Bench {
        fn go(&mut self, st: &mut Studio, a: (f32, f32), b: (f32, f32)) { self.drag(st, Editor::Viewport, at(a.0, a.1), at(b.0, b.1)) }
    }
    fn strokes(st: &Studio) -> &Vec<VStroke> { match st.project.drawing(st.col, st.frame) { Some(Drawing::Vector(v)) => &v.strokes, _ => panic!("no vector drawing") } }
    fn put(st: &mut Studio, l: Vec<Vec<[f32; 3]>>) {
        st.project.ensure_drawing(0, 0, false).unwrap().edit_vector().unwrap().strokes = l.into_iter().map(|p| VStroke::line(p, 0)).collect();
    }
    fn hline() -> Vec<[f32; 3]> { vec![[-200.0, 0.0, 4.0], [200.0, 0.0, 4.0]] }
    fn top(st: &Studio) -> f32 { strokes(st)[0].pts.iter().map(|p| p[1]).fold(f32::MAX, f32::min) }

    #[test]
    fn brush_on_every_level_kind() {
        for k in [LevelKind::Raster, LevelKind::Vector, LevelKind::Toonz] {
            let (mut st, mut b) = view(k, Tool::Brush);
            b.go(&mut st, (-100.0, 0.0), (100.0, 0.0));
            match st.project.drawing(0, 0).unwrap() {
                Drawing::Raster(r) => assert!(r.px[(200 * 800 + 400) * 4 + 3] > 200),
                Drawing::Vector(v) => assert!(v.strokes.len() == 1 && v.strokes[0].pts[0][1].abs() < 1.0),
                Drawing::Toonz(c) => assert_eq!(crate::raster_tools::unpack(c.px[200 * 800 + 400]), (1, 0, 0)),
            }
        }
    }
    #[test]
    fn pinch_pump_magnet_iron() {
        for t in [Tool::Pinch, Tool::Magnet] {
            let (mut st, mut b) = view(LevelKind::Vector, t);
            put(&mut st, vec![hline()]);
            b.go(&mut st, (0.0, 0.0), (0.0, -60.0));
            assert!(top(&st) < -20.0, "{t:?} {}", top(&st));
        }
        let (mut st, mut b) = view(LevelKind::Vector, Tool::Pump);
        put(&mut st, vec![hline()]);
        b.go(&mut st, (0.0, 0.0), (0.0, -60.0));
        assert!(strokes(&st)[0].pts.iter().any(|p| p[2] > 12.0));
        let (mut st, mut b) = view(LevelKind::Vector, Tool::Iron);
        put(&mut st, vec![vec![[-100.0, 0.0, 4.0], [0.0, -20.0, 4.0], [100.0, 0.0, 4.0]]]);
        for _ in 0..6 { b.go(&mut st, (-30.0, -14.0), (30.0, -14.0)) }
        assert!(top(&st) > -19.5, "{}", top(&st));
    }
    #[test]
    fn cutter_tape_bender() {
        let (mut st, mut b) = view(LevelKind::Vector, Tool::Cutter);
        put(&mut st, vec![hline()]);
        b.go(&mut st, (50.0, 0.0), (50.0, 0.0));
        assert_eq!(strokes(&st).len(), 2);
        st.tool = Tool::Tape;
        put(&mut st, vec![vec![[-200.0, 0.0, 4.0], [-30.0, 0.0, 4.0]], vec![[30.0, 0.0, 4.0], [200.0, 0.0, 4.0]]]);
        b.go(&mut st, (-30.0, 0.0), (30.0, 0.0));
        assert_eq!(strokes(&st).len(), 1);
        st.tool = Tool::Bender;
        b.go(&mut st, (0.0, -60.0), (0.0, 60.0));
        b.go(&mut st, (150.0, 0.0), (120.0, -100.0));
        assert!(top(&st) < -30.0, "{}", top(&st));
    }
    #[test]
    fn control_points_move_and_insert() {
        let (mut st, mut b) = view(LevelKind::Vector, Tool::ControlPoint);
        put(&mut st, vec![hline()]);
        b.go(&mut st, (0.0, 0.0), (0.0, 0.0));
        assert_eq!(strokes(&st)[0].nodes.len(), 2);
        b.go(&mut st, (200.0, 0.0), (200.0, -80.0));
        assert!((strokes(&st)[0].pts.last().unwrap()[1] + 80.0).abs() < 2.0);
        assert_eq!(st.view.cp, Some((0, Some(1))));
    }
    #[test]
    fn select_move_scale_vector() {
        let (mut st, mut b) = view(LevelKind::Vector, Tool::Select);
        st.opt.select = crate::tools::Region::Rect;
        put(&mut st, vec![vec![[-50.0, -50.0, 4.0], [50.0, 50.0, 4.0]]]);
        b.go(&mut st, (-120.0, -120.0), (120.0, 120.0));
        assert_eq!(st.view.selected, [0]);
        b.go(&mut st, (10.0, 0.0), (40.0, 20.0));
        assert!((strokes(&st)[0].pts[0][0] + 20.0).abs() < 2.0, "{:?}", strokes(&st)[0].pts);
        let w = |st: &Studio| strokes(st)[0].pts[1][0] - strokes(st)[0].pts[0][0];
        b.go(&mut st, (80.0, 70.0), (130.0, 120.0));
        assert!(w(&st) > 130.0, "{}", w(&st));
        canvas::copy(&mut st);
        canvas::paste(&b.ctx, &mut st);
        assert_eq!(strokes(&st).len(), 2);
        canvas::delete(&mut st);
        assert_eq!(strokes(&st).len(), 1);
    }
    /// The anchor point: placed by hand, what turns, scales and flips does so about it, and it follows.
    #[test]
    fn the_anchor_of_a_selection_can_be_placed() {
        use canvas::Tune;
        let (mut st, mut b) = view(LevelKind::Vector, Tool::Select);
        put(&mut st, vec![vec![[-50.0, -50.0, 4.0], [50.0, 50.0, 4.0]]]);
        st.view.selected = vec![0];
        b.frame(&mut st, Editor::Viewport, vec![]);
        let near = |a: (f32, f32), b: (f32, f32)| assert!((a.0 - b.0).hypot(a.1 - b.1) < 0.6, "{a:?} instead of {b:?}");
        let end = |st: &Studio, i: usize| { let p = strokes(st)[0].pts[i]; (p[0], p[1]) };
        near(canvas::anchor(&st).unwrap(), (0.0, 0.0));
        // A press that does not move leaves it; dragged near a corner, it goes right on it.
        b.go(&mut st, (0.0, 0.0), (0.0, 0.0));
        assert!(!canvas::pose(&st).unwrap().3);
        b.go(&mut st, (0.0, 0.0), (47.0, 53.0));
        assert_eq!(canvas::anchor(&st), Some((50.0, 50.0)));
        near(end(&st, 0), (-50.0, -50.0));
        // The opposite corner scales from it, a quarter turn and a flip leave it in place.
        b.go(&mut st, (-50.0, -50.0), (-150.0, -150.0));
        near(end(&st, 1), (50.0, 50.0));
        near(end(&st, 0), (-150.0, -150.0));
        canvas::tune(&mut st, Tune::Turn(90.0));
        canvas::tuned(&mut st);
        near(end(&st, 0), (250.0, -150.0));
        assert!((canvas::pose(&st).unwrap().2 - 90.0).abs() < 0.01);
        canvas::flip_op(&mut st, false);
        near(end(&st, 0), (-150.0, -150.0));
        assert!((canvas::pose(&st).unwrap().2 + 90.0).abs() < 0.01);
        near(canvas::anchor(&st).unwrap(), (50.0, 50.0));
        // Moved with the selection, by a number too; Ctrl + R does it once more.
        canvas::tune(&mut st, Tune::Move(10.5, 0.0));
        canvas::tuned(&mut st);
        near(canvas::anchor(&st).unwrap(), (60.5, 50.0));
        crate::repeat::again(&mut st);
        near(canvas::anchor(&st).unwrap(), (71.0, 50.0));
        // Alt + click brings it anywhere, a double click puts it back in the centre.
        b.mods = Modifiers::ALT;
        b.go(&mut st, (-220.0, 30.0), (-220.0, 30.0));
        b.mods = Modifiers::NONE;
        near(canvas::anchor(&st).unwrap(), (-220.0, 30.0));
        assert_eq!(st.view.selected, [0], "still selected");
        b.t += 1.0;
        for _ in 0..2 {
            let q = at(-220.0, 30.0);
            for pressed in [true, false] { b.frame(&mut st, Editor::Viewport, vec![egui::Event::PointerButton { pos: egui::pos2(q.0, q.1), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]) }
        }
        assert!(!canvas::pose(&st).unwrap().3, "back in the centre");
        // Another selection has its own.
        canvas::set_anchor(&mut st, Some((5.0, 5.0)));
        st.view.selected.clear();
        b.frame(&mut st, Editor::Viewport, vec![]);
        st.view.selected = vec![0];
        assert!(!canvas::pose(&st).unwrap().3);
    }
    /// Turned about its centre and back, a stroke of any shape is where it was.
    #[test]
    fn turning_a_selection_back_brings_it_back() {
        use canvas::Tune;
        let (mut st, _) = view(LevelKind::Vector, Tool::Select);
        put(&mut st, vec![vec![[0.0, 0.0, 4.0], [100.0, 0.0, 4.0], [100.0, 30.0, 4.0]]]);
        st.view.selected = vec![0];
        let was = strokes(&st)[0].pts.clone();
        for a in [30.0, 25.0, -55.0] { canvas::tune(&mut st, Tune::Turn(a)); canvas::tuned(&mut st) }
        for (a, b) in was.iter().zip(&strokes(&st)[0].pts) { assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 0.01, "{a:?} {b:?}") }
    }
    /// Pixels flipped twice, or turned four times by a quarter, are the very same: nothing is blurred.
    #[test]
    fn flipped_pixels_stay_sharp() {
        for k in [LevelKind::Raster, LevelKind::Toonz] {
            let (mut st, mut b) = view(k, Tool::Brush);
            b.go(&mut st, (-60.0, -20.0), (30.0, 35.0));
            let px = |st: &Studio| match st.project.drawing(0, 0).unwrap() {
                Drawing::Raster(r) => r.px.full().to_vec(),
                Drawing::Toonz(c) => c.px.full().iter().flat_map(|p| p.to_le_bytes()).collect(),
                _ => vec![],
            };
            let was = px(&st);
            let mut lift = |st: &mut Studio| {
                st.tool = Tool::Select;
                st.opt.select = crate::tools::Region::Rect;
                b.go(st, (-90.0, -70.0), (90.0, 70.0));
                assert!(st.view.float.is_some());
            };
            for upright in [false, true] {
                lift(&mut st);
                canvas::flip_op(&mut st, upright);
                canvas::drop_float(&mut st);
                assert!(px(&st) != was, "{k:?} not flipped");
                lift(&mut st);
                canvas::flip_op(&mut st, upright);
                canvas::drop_float(&mut st);
                assert!(px(&st) == was, "{k:?} blurred");
            }
        }
    }
    /// The box fits the pixels, not what was drawn around them, which still moves them. A small one
    /// moves too, though its corners cover it.
    #[test]
    fn a_loose_selection_fits_its_pixels_and_moves_from_anywhere() {
        let (mut st, mut b) = view(LevelKind::Raster, Tool::Brush);
        b.go(&mut st, (-3.0, 0.0), (3.0, 0.0));
        st.tool = Tool::Select;
        st.opt.select = crate::tools::Region::Rect;
        b.go(&mut st, (-100.0, -80.0), (150.0, 120.0));
        let (at, size, ..) = canvas::pose(&st).unwrap();
        assert!(size.0 < 40.0 && size.1 < 40.0 && at.0.hypot(at.1) < 4.0, "{at:?} {size:?}");
        b.go(&mut st, (110.0, 90.0), (150.0, 90.0));
        b.go(&mut st, (40.0, 0.0), (40.0, 30.0));
        let (to, now, ..) = canvas::pose(&st).unwrap();
        assert!((to.0 - at.0 - 40.0).abs() < 0.6 && (to.1 - at.1 - 30.0).abs() < 0.6 && (now.0 - size.0).abs() < 0.1, "{at:?} {to:?} {now:?}");
        // Around nothing, nothing is selected.
        canvas::drop_float(&mut st);
        b.go(&mut st, (-150.0, -120.0), (-90.0, -60.0));
        assert!(st.view.float.is_none());
    }
    /// The numbers of the options bar: typed, then Enter.
    #[test]
    fn a_selection_moves_by_a_typed_number() {
        for k in [LevelKind::Vector, LevelKind::Raster] {
            let mut d = Desk::new();
            d.st.project.remove_column(0);
            d.st.add_layer(k);
            if k == LevelKind::Vector {
                put(&mut d.st, vec![vec![[-50.0, -50.0, 4.0], [50.0, 50.0, 4.0]]]);
                d.st.set_tool(Tool::Select);
                d.st.view.selected = vec![0];
            } else {
                let c = d.plan().view.center() + egui::vec2(0.0, 300.0);
                d.st.set_tool(Tool::Brush);
                d.drag(c, c + egui::vec2(60.0, 0.0));
                d.st.set_tool(Tool::Select);
                d.st.opt.select = crate::tools::Region::Rect;
                d.drag(c - egui::vec2(80.0, 80.0), c + egui::vec2(120.0, 80.0));
                assert!(d.st.view.float.is_some());
            }
            d.run(vec![]);
            let was = canvas::pose(&d.st).unwrap();
            let o = d.plan().options;
            // Transform, then its first number.
            for q in [egui::pos2(o.min.x + 310.0, o.center().y), egui::pos2(o.min.x + 423.0, o.center().y + 32.0)] {
                d.run(vec![egui::Event::PointerMoved(q)]);
                d.press(q, egui::PointerButton::Primary, true);
                d.press(q, egui::PointerButton::Primary, false);
                d.run(vec![]);
            }
            assert!(d.b.ctx.wants_keyboard_input(), "{k:?}: no number there");
            // The pointer goes back over the drawing meanwhile.
            d.run(vec![egui::Event::PointerMoved(egui::pos2(700.0, 450.0))]);
            d.key(Key::A, Modifiers::COMMAND);
            d.run(vec![egui::Event::Text("123".into())]);
            assert!((canvas::pose(&d.st).unwrap().0.0 - was.0.0).abs() < 0.01, "not before Enter");
            d.key(Key::Enter, Modifiers::NONE);
            d.run(vec![]);
            let now = canvas::pose(&d.st).unwrap_or_else(|| panic!("{k:?}: put down by the Enter of the number"));
            assert!((now.0.0 - 123.0).abs() < 0.01 && (now.0.1 - was.0.1).abs() < 0.01, "{k:?} {:?} {:?}", was.0, now.0);
            assert_eq!(d.st.tool, Tool::Select);
        }
    }
    /// The selection tool starts by hand, not as a rectangle.
    #[test]
    fn select_starts_freehand() {
        for k in [LevelKind::Raster, LevelKind::Vector, LevelKind::Toonz] {
            let (mut st, mut b) = view(k, Tool::Brush);
            b.go(&mut st, (-10.0, 0.0), (10.0, 0.0));
            st.tool = Tool::Select;
            assert_eq!(st.opt.select, crate::tools::Region::Freehand);
            canvas_region(&mut st, &mut b);
            if k == LevelKind::Vector { assert_eq!(st.view.selected, [0]) } else { assert!(st.view.float.is_some(), "{k:?}") }
        }
    }
    #[test]
    fn select_moves_raster_pixels_and_commits() {
        for k in [LevelKind::Raster, LevelKind::Toonz] {
            let (mut st, mut b) = view(k, Tool::Brush);
            b.go(&mut st, (-30.0, 0.0), (30.0, 0.0));
            st.tool = Tool::Select;
            st.opt.select = crate::tools::Region::Rect;
            b.go(&mut st, (-60.0, -40.0), (60.0, 40.0));
            assert!(st.view.float.is_some(), "{k:?}");
            b.go(&mut st, (0.0, 10.0), (0.0, 110.0));
            st.tool = Tool::Brush;
            b.frame(&mut st, Editor::Viewport, vec![]);
            assert!(st.view.float.is_none());
            let row = |y: usize| match st.project.drawing(0, 0).unwrap() {
                Drawing::Raster(r) => r.px[(y * 800 + 400) * 4 + 3] > 128,
                Drawing::Toonz(c) => c.px[y * 800 + 400] != crate::raster_tools::EMPTY,
                _ => false,
            };
            assert!(!row(200) && row(300), "{k:?}");
        }
    }
    #[test]
    fn geometric_then_fill_on_every_kind() {
        for k in [LevelKind::Raster, LevelKind::Vector, LevelKind::Toonz] {
            let (mut st, mut b) = view(k, Tool::Geometric);
            b.go(&mut st, (-80.0, -60.0), (80.0, 60.0));
            st.tool = Tool::Fill;
            st.palette_mut().unwrap().extend([[40, 40, 40, 255], [200, 45, 45, 255]]);
            st.pick_style(2);
            b.go(&mut st, (0.0, 0.0), (0.0, 0.0));
            let f = crate::render::render_frame(&st.project, 0, 1.0, true);
            let px = |x: u32, y: u32| { let p = f.pixel(x, y).unwrap(); [p.red(), p.green(), p.blue()] };
            assert_eq!(px(400, 200), [200, 45, 45], "{k:?}");
            assert_eq!(px(400, 50), [255, 255, 255], "{k:?} leaked");
            assert!(px(400, 259)[0] < 120, "{k:?} outline {:?}", px(400, 259));
        }
    }
    #[test]
    fn eraser_modes() {
        for k in [LevelKind::Raster, LevelKind::Vector, LevelKind::Toonz] {
            for r in [crate::tools::Region::Normal, crate::tools::Region::Rect, crate::tools::Region::Freehand] {
                let (mut st, mut b) = view(k, Tool::Brush);
                b.go(&mut st, (-100.0, 0.0), (100.0, 0.0));
                st.tool = Tool::Eraser;
                (st.opt.erase, st.opt.size) = (r, 40.0);
                if r == crate::tools::Region::Freehand {
                    canvas_region(&mut st, &mut b);
                } else { b.go(&mut st, (-20.0, -30.0), (20.0, 30.0)) }
                let f = crate::render::render_frame(&st.project, 0, 1.0, false);
                assert_eq!(f.pixel(400, 200).unwrap().alpha(), 0, "{k:?} {r:?}");
                assert!(f.pixel(320, 200).unwrap().alpha() > 100, "{k:?} {r:?}");
            }
        }
    }
    fn canvas_region(st: &mut Studio, b: &mut Bench) {
        let pts = [(-25.0, -30.0), (25.0, -30.0), (25.0, 30.0), (-25.0, 30.0)];
        b.frame(st, Editor::Viewport, vec![]);
        let pos = |p: (f32, f32)| { let q = at(p.0, p.1); egui::pos2(q.0, q.1) };
        let ev = |p, pressed| egui::Event::PointerButton { pos: pos(p), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        b.frame(st, Editor::Viewport, vec![egui::Event::PointerMoved(pos(pts[0]))]);
        b.frame(st, Editor::Viewport, vec![ev(pts[0], true)]);
        for p in pts { b.frame(st, Editor::Viewport, vec![egui::Event::PointerMoved(pos(p))]) }
        b.frame(st, Editor::Viewport, vec![ev(pts[3], false)]);
    }
    #[test]
    fn type_tool_writes_outlines() {
        let (mut st, mut b) = view(LevelKind::Vector, Tool::Type);
        b.go(&mut st, (-100.0, 50.0), (-100.0, 50.0));
        assert!(st.modal());
        b.frame(&mut st, Editor::Viewport, vec![egui::Event::Text("Hi".into())]);
        b.key(&mut st, Editor::Viewport, at(0.0, 0.0), Key::Escape, Modifiers::NONE);
        assert!(!st.modal());
        assert!(strokes(&st).len() >= 2 && strokes(&st).iter().all(|s| s.fill));
    }
    #[test]
    fn skeleton_ik_by_dragging() {
        let (mut st, mut b) = view(LevelKind::Vector, Tool::Skeleton);
        let ids = [0, 1, 2].map(|i| st.project.add_object(format!("b{i}"), ObjKind::Peg));
        for i in 0..3 {
            st.project.object_mut(ids[i]).unwrap().channels[POS_X].default = i as f32 * 100.0;
            if i > 0 { crate::rig::parent_keep(&mut st.project, ids[i], Some(ids[i - 1]), 0.0, true); }
        }
        // the layer's own joint sits at the origin too: move it away
        let o = st.obj;
        st.project.object_mut(o).unwrap().channels[POS_Y].default = 180.0;
        st.opt.skel = crate::tools::SkelMode::Ik;
        b.go(&mut st, (200.0, 0.0), (120.0, -120.0));
        let j = crate::rig::joint(&st.project, ids[2], 0.0);
        assert!((j.0 - 120.0).hypot(j.1 + 120.0) < 3.0, "{j:?}");
    }
    #[test]
    fn hook_and_ruler_and_view_tools() {
        let (mut st, mut b) = view(LevelKind::Vector, Tool::Hook);
        put(&mut st, vec![hline()]);
        b.go(&mut st, (30.0, 10.0), (60.0, 20.0));
        let lv = st.project.columns[0].level;
        let h = st.project.levels[&lv].hooks[&1][&1];
        assert!((h[0] - 60.0).abs() < 1.0 && (h[1] - 20.0).abs() < 1.0);
        st.tool = Tool::Ruler;
        b.go(&mut st, (0.0, 0.0), (30.0, 40.0));
        let (p, q) = st.view.ruler.unwrap();
        assert!(((q.0 - p.0).hypot(q.1 - p.1) - 50.0).abs() < 1.0);
        st.tool = Tool::Rotate;
        b.go(&mut st, (100.0, 0.0), (0.0, 100.0));
        assert!(st.view.rot.abs() > 30.0);
        st.view.rot = 90.0;
        st.tool = Tool::Brush;
        b.go(&mut st, (0.0, -50.0), (0.0, 50.0));
        let p = &strokes(&st).last().unwrap().pts;
        assert!((p[0][0] - p[p.len() - 1][0]).abs() > 80.0, "drawing follows the rotated view");
    }
    #[test]
    fn every_tool_survives_every_level_kind() {
        for k in [LevelKind::Raster, LevelKind::Vector, LevelKind::Toonz] {
            for t in crate::tools::TOOLS {
                let (mut st, mut b) = view(k, t);
                for _ in 0..2 { b.go(&mut st, (-60.0, -20.0), (60.0, 30.0)) }
                st.add_layer(LevelKind::Raster);
                b.go(&mut st, (-10.0, 0.0), (10.0, 5.0));
                st.undo();
            }
        }
    }
    #[test]
    fn level_conversion_keeps_the_picture() {
        for to in [LevelKind::Raster, LevelKind::Toonz] {
            let (mut st, mut b) = view(LevelKind::Vector, Tool::Geometric);
            b.go(&mut st, (-80.0, -60.0), (80.0, 60.0));
            let lv = st.project.columns[0].level;
            let before = crate::render::render_frame(&st.project, 0, 1.0, true);
            let pal = st.project.level_palette(lv).to_vec();
            panels::convert_level(&mut st.project, lv, to, &pal);
            let after = crate::render::render_frame(&st.project, 0, 1.0, true);
            let worst = before.data().iter().zip(after.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(worst < 12, "{to:?} {worst}");
        }
    }
    fn window(w: f32, h: f32, events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h))), events, ..Default::default() }
    }
    #[test]
    fn the_whole_workspace_renders() {
        let (mut st, b) = (demo(), Bench::new());
        let mut ws = Workspace::new();
        for e in Editor::ALL {
            ws.focus(e, &mut st);
            for s in crate::areas::Side::ALL {
                ws.reveal = Some(s);
                for (w, h) in [(1600.0, 900.0), (1040.0, 660.0), (300.0, 200.0)] {
                    for _ in 0..2 { let _ = b.ctx.run(window(w, h, vec![]), |ctx| ws.show(ctx, &mut st, &mut |_, _| {})); }
                }
            }
        }
    }
    /// Panels must take the pointer: pressing on one may never draw on the canvas beneath.
    #[test]
    fn floating_panels_block_the_canvas() {
        let (mut st, b) = (Studio::new(), Bench::new());
        let mut ws = Workspace::new();
        let p = crate::areas::plan(1400.0, 900.0, &Prefs::default());
        let mut run = |st: &mut Studio, e: Vec<egui::Event>| { let _ = b.ctx.run(window(1400.0, 900.0, e), |ctx| ws.show(ctx, st, &mut |_, _| {})); };
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        for _ in 0..4 { run(&mut st, vec![]) }
        for (name, r) in [("tools", p.tools), ("left", p.left), ("right", p.right), ("options", p.options), ("bottom", p.bottom), ("view", p.view)] {
            let at = r.left_bottom() + egui::vec2(20.0, -3.0);
            run(&mut st, vec![egui::Event::PointerMoved(at)]);
            run(&mut st, vec![button(at, true)]);
            run(&mut st, vec![egui::Event::PointerMoved(at + egui::vec2(30.0, 0.0))]);
            run(&mut st, vec![button(at + egui::vec2(30.0, 0.0), false)]);
            assert!(st.project.drawing(0, 0).is_none(), "{name} let a stroke through");
        }
        let c = p.free.center();
        run(&mut st, vec![egui::Event::PointerMoved(c)]);
        run(&mut st, vec![button(c, true)]);
        for i in 1..6 { run(&mut st, vec![egui::Event::PointerMoved(c + egui::vec2(8.0 * i as f32, 0.0))]) }
        run(&mut st, vec![button(c + egui::vec2(40.0, 0.0), false)]);
        assert!(st.project.drawing(0, 0).is_some(), "the free area must draw");
    }
    /// Whole workspace driven by pointer events.
    struct Desk { texts: Vec<(String, egui::Pos2)>, st: Studio, ws: Workspace, b: Bench, t: f64, tap: crate::shortcuts::Tap }
    impl Desk {
        fn new() -> Self {
            let mut d = Desk { texts: vec![], st: Studio::new(), ws: Workspace::new(), b: Bench::new(), t: 0.0, tap: Default::default() };
            for _ in 0..4 { d.run(vec![]) }
            d
        }
        /// With panels on both sides and at the bottom of every page, to arrange them.
        fn arranged() -> Self {
            let mut d = Self::new();
            d.st.prefs.pages = crate::prefs::first_pages();
            for _ in 0..4 { d.run(vec![]) }
            d
        }
        fn plan(&self) -> crate::areas::Plan { crate::areas::plan(1400.0, 900.0, &self.st.prefs) }
        fn key(&mut self, key: Key, modifiers: Modifiers) {
            for pressed in [true, false] {
                self.run(vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
            }
            self.run(vec![]);
        }
        /// Long enough for a held B or E to set the size.
        fn wait(&mut self) { for _ in 0..15 { self.run(vec![]) } }
        fn run(&mut self, events: Vec<egui::Event>) { self.run_with(events, Modifiers::NONE) }
        /// A frame with these modifier keys held.
        fn run_with(&mut self, events: Vec<egui::Event>, modifiers: Modifiers) {
            self.t += 0.016;
            let Desk { texts, st, ws, b, t, tap } = self;
            let input = egui::RawInput { time: Some(*t), modifiers, ..window(1400.0, 900.0, events) };
            let out = b.ctx.run(input, |ctx| { ws.show(ctx, st, &mut |ui, st| { ui.menu_button("Window", |ui| crate::areas::window_menu(ui, st)); }); crate::shortcuts::sizing(ctx, st); crate::shortcuts::handle(ctx, st, ws, tap); st.style_clipboard(ctx); panels::export_window(ctx, st); crate::pies::window(ctx, st); });
            *texts = out.shapes.iter().filter_map(|s| match &s.shape { egui::Shape::Text(x) => Some((x.galley.text().to_string(), x.visual_bounding_rect().center())), _ => None }).collect();
        }
        /// Where a text was drawn last frame, the topmost one.
        fn find(&self, t: &str) -> Option<egui::Pos2> { self.texts.iter().rev().find(|x| x.0.trim() == t).map(|x| x.1) }
        fn press(&mut self, p: egui::Pos2, button: egui::PointerButton, pressed: bool) {
            self.run(vec![egui::Event::PointerButton { pos: p, button, pressed, modifiers: Modifiers::NONE }]);
        }
        fn drag(&mut self, a: egui::Pos2, b: egui::Pos2) {
            let l = egui::PointerButton::Primary;
            self.run(vec![egui::Event::PointerMoved(a)]);
            self.run(vec![]);
            self.press(a, l, true);
            for i in 1..=10 { self.run(vec![egui::Event::PointerMoved(a + (b - a) * (i as f32 / 10.0))]) }
            self.run(vec![]);
            self.press(b, l, false);
            self.run(vec![]);
        }
    }
    #[test]
    fn toolbar_drag_reorders_and_click_selects() {
        let mut d = Desk::new();
        let o = d.plan().tools.min + egui::vec2(6.0 + 17.0, 6.0 + 16.5);
        let (first, second) = (o, o + egui::vec2(34.0, 0.0));
        let before = d.st.prefs.shown()[0].clone();
        d.drag(second, first);
        let after = d.st.prefs.shown()[0].clone();
        assert_eq!(after[..2], [before[1], before[0]]);
        d.drag(first, first);
        assert_eq!(d.st.tool, after[0], "a plain click still selects the tool");
        assert!(d.st.project.drawing(0, 0).is_none());
    }
    #[test]
    fn right_click_on_the_toolbar_opens_customization() {
        let mut d = Desk::new();
        let p = d.plan().tools.min + egui::vec2(23.0, 22.0);
        d.run(vec![egui::Event::PointerMoved(p)]);
        d.press(p, egui::PointerButton::Secondary, true);
        d.press(p, egui::PointerButton::Secondary, false);
        assert!(d.ws.customize.is_some());
        for _ in 0..3 { d.run(vec![]) }
        let mut d = Desk::new();
        let p = d.plan().free.center();
        d.run(vec![egui::Event::PointerMoved(p)]);
        d.press(p, egui::PointerButton::Secondary, true);
        d.press(p, egui::PointerButton::Secondary, false);
        assert!(d.ws.customize.is_none(), "only the toolbar opens it");
    }
    /// Title bar of a card, from the rectangles the workspace recorded while drawing.
    fn title(d: &Desk, s: crate::areas::Side) -> egui::Pos2 {
        let r = d.ws.cards.iter().find(|c| c.0 == s).unwrap_or_else(|| panic!("{s:?} is not shown")).2;
        egui::pos2(r.center().x, r.min.y + 13.0)
    }
    #[test]
    fn cards_stack_reorder_and_cross_panels_by_dragging() {
        use crate::areas::Side;
        let mut d = Desk::arranged();
        assert_eq!(d.st.prefs.list(false), [Side::Color, Side::Brushes]);
        let (a, b) = (title(&d, Side::Brushes), title(&d, Side::Color));
        d.drag(a, b - egui::vec2(0.0, 8.0));
        assert_eq!(d.st.prefs.list(false), [Side::Brushes, Side::Color], "reordered inside the panel");
        let (a, b) = (title(&d, Side::Color), title(&d, Side::Properties));
        d.drag(a, b - egui::vec2(0.0, 8.0));
        assert_eq!(d.st.prefs.list(false), [Side::Brushes]);
        let r = d.st.prefs.list(true);
        assert_eq!(r.iter().position(|s| *s == Side::Color).unwrap() + 1, r.iter().position(|s| *s == Side::Properties).unwrap(), "dropped exactly above Properties: {r:?}");
        let a = title(&d, Side::Brushes);
        let p = d.plan().right;
        d.drag(a, egui::pos2(p.center().x, p.max.y - 12.0));
        assert!(d.st.prefs.list(false).is_empty() && d.plan().left.width() == 0.0, "an empty panel takes no room");
        for _ in 0..3 { d.run(vec![]) }
        assert!(d.st.project.drawing(0, 0).is_none());
    }
    #[test]
    fn a_click_folds_a_card() {
        use crate::areas::Side;
        let mut d = Desk::new();
        let a = title(&d, Side::Color);
        d.drag(a, a);
        assert!(d.st.prefs.folded(Side::Color));
        for _ in 0..30 { d.run(vec![]) }
        let r = d.ws.cards.iter().find(|c| c.0 == Side::Color).unwrap().2;
        assert!(r.height() < 40.0, "folded card is only its title: {r:?}");
    }
    #[test]
    fn xsheet_mode_moves_cards_left_and_restores_them() {
        use crate::areas::Side;
        let mut d = Desk::arranged();
        let before = d.st.prefs.clone();
        d.key(Key::F2, Modifiers::NONE);
        for _ in 0..4 { d.run(vec![]) }
        assert_eq!(d.st.prefs.page, crate::prefs::XSHEET);
        assert!(d.ws.cards.iter().all(|c| (c.1 == crate::prefs::Zone::Right) == (c.0 == Side::Xsheet)), "the sheet is on the right, the rest on the left");
        assert!(d.ws.cards.len() == 4);
        let (a, b) = (title(&d, Side::Brushes), title(&d, Side::Color));
        d.drag(a, b - egui::vec2(0.0, 8.0));
        assert_eq!(d.st.prefs.list(false)[0], Side::Brushes);
        d.key(Key::F1, Modifiers::NONE);
        assert_eq!(d.st.prefs.pages[0], before.pages[0]);
    }
    #[test]
    fn toolbar_edge_switches_between_one_column_and_a_grid() {
        let mut d = Desk::new();
        let r = d.plan().tools;
        let e = egui::pos2(r.max.x - 2.0, r.center().y);
        d.drag(e, egui::pos2(r.min.x + 30.0, e.y));
        assert_eq!(d.st.prefs.cols, 1);
        let r = d.plan().tools;
        assert!(r.width() < 50.0);
        let e = egui::pos2(r.max.x - 2.0, r.center().y);
        d.drag(e, egui::pos2(r.min.x + 34.0 * 5.0, e.y));
        assert_eq!(d.st.prefs.cols, 5);
    }
    #[test]
    fn default_shortcuts_work() {
        let mut d = Desk::new();
        d.key(Key::E, Modifiers::NONE);
        assert_eq!(d.st.tool, Tool::Eraser);
        d.key(Key::B, Modifiers::NONE);
        assert_eq!(d.st.tool, Tool::Brush);
        d.key(Key::N, Modifiers::ALT);
        assert_eq!(d.st.project.columns.len(), 2);
        d.key(Key::Space, Modifiers::NONE);
        assert!(d.st.playing);
        d.key(Key::Space, Modifiers::NONE);
        assert!(!d.st.playing);
    }
    #[test]
    fn space_drag_pans_without_playing() {
        let mut d = Desk::new();
        let c = d.plan().free.center();
        let space = |pressed| egui::Event::Key { key: Key::Space, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        d.run(vec![space(true)]);
        let pan = d.st.view.pan;
        d.drag(c, c + egui::vec2(60.0, 0.0));
        d.run(vec![space(false)]);
        d.run(vec![]);
        assert!(!d.st.playing && d.st.view.pan != pan && d.st.project.drawing(0, 0).is_none());
    }
    #[test]
    fn ctrl_space_turns_the_view_about_the_sheet_and_ctrl_shift_space_puts_it_back() {
        let mut d = Desk::new();
        let middle = |d: &Desk| d.plan().free.center() + d.st.view.pan + d.st.view.sheet;
        let space = |pressed, modifiers| egui::Event::Key { key: Key::Space, physical_key: None, pressed, repeat: false, modifiers };
        let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
        let shift = ctrl | Modifiers::SHIFT;
        let tap = |d: &mut Desk, m: Modifiers| {
            for pressed in [true, false] { d.run_with(vec![space(pressed, m)], m) }
            for _ in 0..3 { d.run(vec![]) }
        };
        // The sheet out of the middle of the viewport, then away from the origin of the scene too.
        for camera in [0.0, 150.0] {
            let id = d.st.project.camera;
            d.st.project.object_mut(id).unwrap().channels[POS_X].set_key(0.0, camera);
            d.st.view.camera_view = camera == 0.0;
            d.st.view.pan = egui::vec2(60.0, 20.0);
            d.run(vec![]);
            assert_eq!(d.st.view.sheet.x > 10.0, camera > 0.0);
            let (c, pan) = (middle(&d), d.st.view.pan);
            let l = egui::PointerButton::Primary;
            let at = |a: f32| c + egui::Vec2::angled(a.to_radians()) * 120.0;
            d.run_with(vec![egui::Event::PointerMoved(at(0.0)), space(true, ctrl)], ctrl);
            d.run_with(vec![], ctrl);
            let angle = |d: &Desk| format!("{}°", (d.st.view.rot * 10.0).round() / 10.0);
            assert!(d.find(&angle(&d)).is_some(), "the rose shows as soon as the keys are held");
            d.run_with(vec![egui::Event::PointerButton { pos: at(0.0), button: l, pressed: true, modifiers: ctrl }], ctrl);
            for i in 1..=10 { d.run_with(vec![egui::Event::PointerMoved(at(5.0 * i as f32))], ctrl) }
            d.run_with(vec![egui::Event::PointerButton { pos: at(50.0), button: l, pressed: false, modifiers: ctrl }], ctrl);
            d.run_with(vec![space(false, ctrl)], ctrl);
            for _ in 0..3 { d.run(vec![]) }
            let rot = d.st.view.rot;
            assert!((rot - 50.0).abs() < 0.5, "{rot}");
            assert!(middle(&d).distance(c) < 0.1, "about the sheet: {:?} {c:?}", middle(&d));
            assert!(d.find(&angle(&d)).is_none() && !d.st.playing && d.st.project.drawing(0, 0).is_none());
            // Tapped, it does not play either.
            tap(&mut d, ctrl);
            assert!(!d.st.playing && d.st.view.rot == rot);
            tap(&mut d, ctrl | Modifiers::SHIFT);
            assert!(!d.st.playing && d.st.view.rot == 0.0 && (d.st.view.pan - pan).length() < 0.1);
            assert!(middle(&d).distance(c) < 0.1);
            // Shift after Ctrl + Space, the keys alone and then in the middle of a drag.
            d.st.view.turn_to(40.0);
            d.run_with(vec![space(true, ctrl)], ctrl);
            d.run_with(vec![], ctrl);
            assert!(d.st.view.rot == 40.0);
            d.run_with(vec![], shift);
            assert!(d.st.view.rot == 0.0);
            d.run_with(vec![egui::Event::PointerMoved(at(0.0))], ctrl);
            d.run_with(vec![egui::Event::PointerButton { pos: at(0.0), button: l, pressed: true, modifiers: ctrl }], ctrl);
            for i in 1..=5 { d.run_with(vec![egui::Event::PointerMoved(at(5.0 * i as f32))], ctrl) }
            assert!(d.st.view.rot > 20.0);
            d.run_with(vec![], shift);
            for i in 6..=10 { d.run_with(vec![egui::Event::PointerMoved(at(5.0 * i as f32))], shift) }
            assert!(d.st.view.rot == 0.0, "the drag ended: {}", d.st.view.rot);
            d.run_with(vec![egui::Event::PointerButton { pos: at(50.0), button: l, pressed: false, modifiers: shift }], shift);
            d.run_with(vec![space(false, shift)], shift);
            for _ in 0..3 { d.run(vec![]) }
            assert!(!d.st.playing && middle(&d).distance(c) < 0.1 && d.st.project.drawing(0, 0).is_none());
        }
        assert_eq!(d.st.tool, Tool::Brush);
    }
    #[test]
    fn rebound_keys_replace_the_old_ones() {
        let mut d = Desk::new();
        let defs = crate::shortcuts::all();
        let brush = defs.iter().find(|x| x.action == crate::shortcuts::Action::Tool(Tool::Brush)).unwrap();
        d.st.tool = Tool::Eraser;
        d.st.prefs.keys.set(brush, Some(crate::shortcuts::Binding { key: Key::Q, ctrl: false, shift: false, alt: false }));
        d.key(Key::B, Modifiers::NONE);
        assert_eq!(d.st.tool, Tool::Eraser);
        d.key(Key::Q, Modifiers::NONE);
        assert_eq!(d.st.tool, Tool::Brush);
        // Capturing a key must not also run it.
        d.st.show_prefs = true;
        d.ws.capture(&brush.id);
        d.key(Key::E, Modifiers::NONE);
        assert_eq!(d.st.tool, Tool::Brush, "E was captured, not executed");
        assert_eq!(d.st.prefs.keys.get(brush).unwrap().text(), "E");
    }
    #[test]
    fn preferences_window_opens() {
        let mut d = Desk::new();
        d.st.show_prefs = true;
        for _ in 0..4 { d.run(vec![]) }
        assert!(d.st.show_prefs);
        assert_eq!(d.st.prefs, Prefs::default(), "looking at preferences changes nothing");
    }
    #[test]
    fn every_layer_has_its_own_styles_starting_with_black() {
        use crate::model::INK;
        let mut st = Studio::new();
        st.add_layer(LevelKind::Toonz);
        let a = st.col;
        assert_eq!(st.palette(), &[INK], "a new layer has one black style");
        st.palette_mut().unwrap().push([255, 0, 0, 255]);
        st.add_layer(LevelKind::Toonz);
        assert_eq!(st.palette(), &[INK], "the next layer does not get them");
        assert_eq!(st.project.column_palette(a).len(), 2);
        st.pick_style(1);
        st.select_column(st.project.columns.len() - 1);
        assert!(st.style < st.palette().len(), "the style stays one the layer has");
        // Older scenes: every level gets a copy of the shared palette.
        let mut p = Project::new();
        p.add_column(LevelKind::Toonz);
        p.palette = vec![[1, 2, 3, 255], [4, 5, 6, 255]];
        for l in p.levels.values_mut() { l.palette.clear() }
        p.split_palette();
        assert_eq!(p.column_palette(0), &p.palette[..]);
    }
    #[test]
    fn the_colour_wheel_always_shows_the_active_style() {
        use crate::model::INK;
        let red = [200, 30, 30, 255];
        let mut d = Desk::new();
        d.st.add_layer(LevelKind::Toonz);
        let a = d.st.col;
        d.st.palette_mut().unwrap().push(red);
        d.st.pick_style(1);
        d.st.add_layer(LevelKind::Toonz);
        let b = d.st.col;
        d.st.select_column(a);
        d.settle();
        assert_eq!((d.st.style, d.st.color), (1, red), "back on the first layer: its style 1");
        d.st.select_column(b);
        d.settle();
        assert_eq!((d.st.style, d.st.color), (0, INK), "the other layer has only black");
        // Its style changed elsewhere (undo, another panel): the wheel follows.
        d.st.palette_mut().unwrap()[0] = [10, 120, 40, 255];
        d.settle();
        assert_eq!(d.st.color, [10, 120, 40, 255]);
        // Same style number, another layer with another colour there.
        d.st.palette_mut().unwrap().push([0, 0, 250, 255]);
        d.st.pick_style(1);
        d.st.select_column(a);
        d.settle();
        assert_eq!(d.st.color, red);
        // A colour picked on the wheel is the style's from then on.
        d.st.set_color([1, 2, 3, 255]);
        d.settle();
        assert_eq!((d.st.color, d.st.palette()[1]), ([1, 2, 3, 255], [1, 2, 3, 255]));
    }
    #[test]
    fn a_new_layer_goes_just_above_the_active_one() {
        let mut st = Studio::new();
        for _ in 0..3 { st.add_layer(LevelKind::Raster) }
        let n = st.project.columns.len();
        st.select_column(0);
        let below = st.project.columns[0].obj;
        st.add_layer(LevelKind::Vector);
        assert_eq!(st.project.columns.len(), n + 1);
        assert_eq!(st.col, 1, "right above the selected layer");
        assert_eq!(st.project.columns[0].obj, below);
        // In a group, the new layer joins it just above the active member.
        let objs: Vec<u32> = st.project.columns[1..3].iter().map(|c| c.obj).collect();
        let g = st.project.add_group(&objs, None);
        let c = st.project.column_of(objs[0]).unwrap();
        st.select_column(c);
        st.add_layer(LevelKind::Raster);
        assert_eq!(st.col, c + 1);
        assert_eq!(st.project.columns[st.col].group, Some(g));
        assert_eq!(st.project.column_of(objs[1]), Some(c + 2), "the layer above moves up");
    }
    #[test]
    fn playback_runs_when_no_effect_frame_is_loading() {
        let mut st = Studio::new();
        st.add_layer(LevelKind::Raster);
        st.project.columns[0].cells = vec![None; 10];
        st.view.fx_live = true;
        st.toggle_play();
        let f = st.frame;
        st.advance(1.0 / st.project.fps);
        assert!(st.frame != f, "nothing is being rendered ahead, so nothing is waited for");
        assert!(crate::canvas::View::default().outside, "what is outside the camera shows by default");
    }
    #[test]
    fn onion_skin_is_per_layer() {
        let mut st = Studio::new();
        st.add_layer(LevelKind::Vector);
        assert!(st.project.columns.iter().all(|c| c.onion), "onion skin is on by default");
        st.project.columns[0].onion = false;
        assert!(st.project.columns[1].onion, "layers are independent");
        st.prefs.onion_new_layers = false;
        st.add_layer(LevelKind::Raster);
        assert!(!st.project.columns.last().unwrap().onion, "the preference turns it off for new layers");
        st.project.columns[0].onion = true;
        let json = serde_json::to_string(&st.project).unwrap();
        let old = json.replace(",\"onion\":true", "").replace(",\"onion\":false", "");
        assert!(serde_json::from_str::<Project>(&json).unwrap().columns[0].onion);
        assert!(!serde_json::from_str::<Project>(&old).unwrap().columns[0].onion, "older scenes still load");
    }

    #[test]
    fn closing_floating_and_docking_a_card() {
        use crate::{areas::Side, prefs::Place};
        let mut d = Desk::arranged();
        let a = title(&d, Side::Scene);
        let c = d.plan().free.center();
        d.drag(a, c);
        assert_eq!(d.st.prefs.place(Side::Scene), Place::Float, "dropped on the canvas, it floats");
        for _ in 0..3 { d.run(vec![]) }
        let r = d.st.prefs.cur().floating[0].rect;
        let grab = egui::pos2(r[0] + r[2] / 2.0, r[1] + 14.0);
        d.drag(grab, grab + egui::vec2(-60.0, 20.0));
        let q = d.st.prefs.cur().floating[0].rect;
        assert!((q[0] - r[0] + 60.0).abs() < 8.0 && (q[1] - r[1] - 20.0).abs() < 8.0, "its title moves it: {r:?} {q:?}");
        let grab = egui::pos2(q[0] + q[2] / 2.0, q[1] + 14.0);
        let t = title(&d, Side::Brushes);
        d.drag(grab, t - egui::vec2(0.0, 8.0));
        assert_eq!(d.st.prefs.list(false), [Side::Color, Side::Scene, Side::Brushes], "and docks where it is dropped");
        for _ in 0..3 { d.run(vec![]) }
        let h = d.ws.cards.iter().find(|c| c.0 == Side::Scene).unwrap().2;
        let x = egui::pos2(h.max.x - 13.0, h.min.y + 14.0);
        d.drag(x, x);
        assert_eq!(d.st.prefs.place(Side::Scene), Place::Closed);
        assert!(d.st.project.drawing(0, 0).is_none());
    }
    #[test]
    fn window_menu_opens_drags_and_toggles_panels() {
        use crate::{areas::Side, prefs::Place};
        // First menu button, then the rows of the popup below it.
        let open = |d: &mut Desk| { let m = d.plan().menu.left_center() + egui::vec2(35.0, 0.0); d.drag(m, m); for _ in 0..4 { d.run(vec![]) } };
        let row = |i: usize| egui::pos2(100.0, 72.0 + 33.0 * i as f32);
        let mut d = Desk::arranged();
        open(&mut d);
        d.drag(row(3), row(3));
        assert_eq!(d.st.prefs.place(Side::Stage), Place::Right, "a click opens a closed panel");
        let mut d = Desk::arranged();
        open(&mut d);
        let t = title(&d, Side::Properties);
        d.drag(row(3), t - egui::vec2(0.0, 8.0));
        assert_eq!(d.st.prefs.list(true), [Side::Scene, Side::Stage, Side::Properties], "dragged out of the menu into a stack");
        let mut d = Desk::arranged();
        open(&mut d);
        let c = d.plan().free.center() + egui::vec2(100.0, 40.0);
        d.drag(row(6), c);
        assert_eq!(d.st.prefs.place(Side::Node), Place::Float);
    }
    #[test]
    fn a_panel_shown_again_comes_back_where_it_was() {
        use crate::{areas::Side, prefs::{Place, Zone}};
        let mut d = Desk::new();
        d.st.prefs.dock(Side::Brushes, Zone::Right, Some(Side::Properties));
        let was = d.st.prefs.cur().clone();
        d.st.prefs.close(Side::Brushes);
        assert_eq!(d.st.prefs.place(Side::Brushes), Place::Closed);
        let mut p: Prefs = serde_json::from_str(&serde_json::to_string(&d.st.prefs).unwrap()).unwrap();
        p = p.sane();
        p.open(Side::Brushes);
        assert_eq!(*p.cur(), was, "in its place, also after a restart");
        p.float(Side::Color, 300.0, 200.0);
        p.now().floating[0].rect[2] = 333.0;
        let was = p.cur().clone();
        p.close(Side::Color);
        p.open(Side::Color);
        assert_eq!(*p.cur(), was, "its window too");
    }
    #[test]
    fn gimbal_moves_rotates_and_scales() {
        let get = |st: &Studio, c: usize| st.project.object(st.obj).unwrap().channels[c].eval(0.0);
        let run = |a: (f32, f32), z: (f32, f32)| { let (mut st, mut b) = view(LevelKind::Vector, Tool::Animate); b.go(&mut st, a, z); st };
        let st = run((80.0, 0.0), (120.0, 50.0));
        assert!((get(&st, POS_X) - 40.0).abs() < 1.0 && get(&st, POS_Y) == 0.0, "the red arrow only moves along X");
        let st = run((0.0, -80.0), (30.0, -120.0));
        assert!((get(&st, POS_Y) + 40.0).abs() < 1.0 && get(&st, POS_X) == 0.0);
        let k = 64.0 * 0.70710677;
        let st = run((-k, k), (-64.0, 0.0));
        assert!((get(&st, ROT) - 45.0).abs() < 2.0, "{}", get(&st, ROT));
        let st = run((40.0, 0.0), (80.0, 0.0));
        assert!((get(&st, SCALE_X) - 200.0).abs() < 3.0 && get(&st, SCALE_Y) == 100.0);
        let k = 88.0 * 0.70710677;
        let st = run((k, -k), (k * 1.5, -k * 1.5));
        assert!((get(&st, SCALE_X) - 150.0).abs() < 3.0 && (get(&st, SCALE_Y) - 150.0).abs() < 3.0);
        let st = run((0.0, 0.0), (30.0, 20.0));
        assert!((get(&st, POS_X) - 30.0).abs() < 1.0 && (get(&st, POS_Y) - 20.0).abs() < 1.0);
    }
    #[test]
    fn g_r_s_transform_without_dragging() {
        let get = |st: &Studio, c: usize| st.project.object(st.obj).unwrap().channels[c].eval(0.0);
        let press = |b: &mut Bench, st: &mut Studio, k: Key| b.frame(st, Editor::Viewport, vec![egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        let mv = |b: &mut Bench, st: &mut Studio, x: f32, y: f32| { let q = at(x, y); b.frame(st, Editor::Viewport, vec![egui::Event::PointerMoved(egui::pos2(q.0, q.1))]) };
        let begin = |k: Key| { let (mut st, mut b) = view(LevelKind::Vector, Tool::Animate); mv(&mut b, &mut st, 100.0, 0.0); mv(&mut b, &mut st, 100.0, 0.0); press(&mut b, &mut st, k); (st, b) };
        let (mut st, mut b) = begin(Key::G);
        mv(&mut b, &mut st, 150.0, 30.0);
        assert!((get(&st, POS_X) - 50.0).abs() < 1.0 && (get(&st, POS_Y) - 30.0).abs() < 1.0);
        press(&mut b, &mut st, Key::X);
        assert!(get(&st, POS_Y) == 0.0 && (get(&st, POS_X) - 50.0).abs() < 1.0, "X constrains");
        press(&mut b, &mut st, Key::Y);
        assert!(get(&st, POS_X) == 0.0 && (get(&st, POS_Y) - 30.0).abs() < 1.0, "Y constrains");
        assert!(st.modal());
        press(&mut b, &mut st, Key::Enter);
        assert!(!st.modal() && (get(&st, POS_Y) - 30.0).abs() < 1.0);
        let (mut st, mut b) = begin(Key::R);
        mv(&mut b, &mut st, 0.0, 100.0);
        assert!((get(&st, ROT) - 90.0).abs() < 1.0, "{}", get(&st, ROT));
        press(&mut b, &mut st, Key::Escape);
        assert!(get(&st, ROT) == 0.0 && !st.modal(), "Escape restores");
        let (mut st, mut b) = begin(Key::S);
        mv(&mut b, &mut st, 200.0, 0.0);
        assert!((get(&st, SCALE_X) - 200.0).abs() < 1.0 && (get(&st, SCALE_Y) - 200.0).abs() < 1.0);
    }
    #[test]
    fn numbers_typed_after_g_r_s_are_exact() {
        let get = |st: &Studio, c: usize| st.project.object(st.obj).unwrap().channels[c].eval(0.0);
        let ev = |k: &Key| egui::Event::Key { key: *k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let mv = |b: &mut Bench, st: &mut Studio, x: f32, y: f32| { let q = at(x, y); b.frame(st, Editor::Viewport, vec![egui::Event::PointerMoved(egui::pos2(q.0, q.1))]) };
        // Each key in its frame, then all of them in the same one, as when typing quickly.
        for quick in [false, true] {
            let run = |keys: &[Key]| {
                let (mut st, mut b) = view(LevelKind::Vector, Tool::Animate);
                mv(&mut b, &mut st, 100.0, 0.0);
                mv(&mut b, &mut st, 100.0, 0.0);
                if quick { b.frame(&mut st, Editor::Viewport, keys.iter().map(ev).collect()) } else { for k in keys { b.frame(&mut st, Editor::Viewport, vec![ev(k)]) } }
                // The pointer no longer counts.
                mv(&mut b, &mut st, 160.0, 70.0);
                (st, b)
            };
            use Key::*;
            let (st, _) = run(&[S, Y, Num0, Period, Num5, Enter]);
            assert!(!st.modal());
            assert_eq!((get(&st, SCALE_X), get(&st, SCALE_Y)), (100.0, 50.0));
            assert_eq!(crate::repeat::name(&st), Some("Scale"));
            let (st, _) = run(&[S, Num2]);
            assert_eq!((get(&st, SCALE_X), get(&st, SCALE_Y), st.modal()), (200.0, 200.0, true));
            let (st, _) = run(&[S, X, Num1, Equals]);
            assert_eq!((get(&st, SCALE_X), get(&st, SCALE_Y)), (-100.0, 100.0), "a mirror; = is a minus");
            let (st, _) = run(&[R, Num9, Num0, Minus]);
            assert_eq!(get(&st, ROT), -90.0);
            let (st, _) = run(&[G, Num1, Num2, Y]);
            assert_eq!((get(&st, POS_X), get(&st, POS_Y)), (0.0, 12.0), "the axis can come after");
            let (st, _) = run(&[G, Num1, Num2]);
            assert_eq!((get(&st, POS_X), get(&st, POS_Y)), (12.0, 0.0));
            let (st, _) = run(&[S, Num3, Escape]);
            assert_eq!((get(&st, SCALE_X), st.modal()), (100.0, false));
            let (st, _) = run(&[G, X, Num5, Backspace]);
            assert!((get(&st, POS_X) - 60.0).abs() < 1.0, "erased: the pointer again");
        }
    }
    #[test]
    fn each_scale_has_its_own_curve() {
        let (mut st, mut b) = view(LevelKind::Vector, Tool::Animate);
        st.prefs.auto_key = true;
        let q = at(100.0, 0.0);
        for _ in 0..2 { b.frame(&mut st, Editor::Viewport, vec![egui::Event::PointerMoved(egui::pos2(q.0, q.1))]) }
        let mut keys = |st: &mut Studio, l: &[Key]| for k in l { for pressed in [true, false] { b.frame(st, Editor::Viewport, vec![egui::Event::Key { key: *k, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]) } };
        let n = |st: &Studio| [SCALE_X, SCALE_Y].map(|c| st.project.object(st.obj).unwrap().channels[c].keys.len());
        keys(&mut st, &[Key::S, Key::Num2, Key::Enter]);
        assert_eq!(n(&st), [1, 1], "both at once");
        st.frame = 10;
        keys(&mut st, &[Key::S, Key::Y, Key::Num2, Key::Enter]);
        assert_eq!((n(&st), st.frame), ([1, 2], 10), "one axis: one curve");
        assert_eq!(st.project.object(st.obj).unwrap().channels[SCALE_Y].eval(10.0), 400.0);
    }
    #[test]
    fn onion_dots_toggle_one_frame_at_a_time() {
        let (mut st, mut b) = (Studio::new(), Bench::new());
        st.frame = 10;
        let dot = |f: usize| (392.0 + (f as f32 + 0.5) * 16.0, 34.0);
        let click = |st: &mut Studio, b: &mut Bench, f: usize| b.hold(st, dot(f), dot(f), 1, false);
        assert!(st.view.marks.contains(&-2));
        click(&mut st, &mut b, 8);
        assert!(!st.view.marks.contains(&-2) && st.view.marks.contains(&-3) && st.view.marks.contains(&-1));
        click(&mut st, &mut b, 30);
        assert!(st.view.marks.contains(&20));
        assert_eq!(st.frame, 10, "dots never move the playhead");
        assert!(st.project.columns[0].onion, "choosing frames turns the layer's onion skin on");
        // Dragging across dots paints them all the same way.
        b.hold(&mut st, dot(15), dot(18), 0, false);
        assert!((5..=8).all(|k| st.view.marks.contains(&k)), "{:?}", st.view.marks);
    }
    #[test]
    fn onion_targets_follow_frames_or_exposed_drawings() {
        let mut st = Studio::new();
        (st.project.width, st.project.height) = (4, 4);
        // Drawings held for 3, 2, 4 and 3 frames.
        for f in [0, 3, 5, 9, 12] { st.project.new_drawing(0, f); }
        // Frames: one mark per frame, whatever is exposed.
        let t = canvas::onion_targets(&st.project, 0, 2, false);
        assert!(t.contains(&(-2, 0)) && t.contains(&(30, 32)) && !t.iter().any(|x| x.0 < -2));
        // Exposed Frames Only: one per drawing, on the frame where it starts; holds and the
        // drawing under the playhead are skipped, keys or not.
        let o = st.obj;
        st.project.object_mut(o).unwrap().channels[POS_X].set_key(7.0, 10.0);
        assert_eq!(canvas::onion_targets(&st.project, 0, 10, true), [(-1, 5), (-2, 3), (-3, 0), (1, 12)]);
        assert_eq!(canvas::onion_targets(&st.project, 0, 9, true), [(-1, 5), (-2, 3), (-3, 0), (1, 12)]);
    }
    #[test]
    fn each_onion_skin_has_its_opacity() {
        let mut st = Studio::new();
        (st.project.width, st.project.height) = (4, 4);
        for f in 0..5 { st.project.new_drawing(0, f); }
        (st.frame, st.view.onion_opacity) = (2, 0.5);
        let shown = |st: &Studio| crate::pegs::ghosts(&st.project, &st.view, 0, 2).iter().map(|g| (g.frame, (g.opacity * 100.0).round() as i32)).collect::<Vec<_>>();
        assert_eq!(shown(&st), [(1, 50), (3, 50), (0, 35), (4, 35)], "they fade with the distance");
        st.view.onion_levels = [(-1, 0.2), (1, 0.0), (2, 1.0)].into();
        assert_eq!(shown(&st), [(1, 10), (0, 35), (4, 50)], "one at 0 is not there");
        st.view.onion_opacity = 1.0;
        assert_eq!(shown(&st), [(1, 20), (0, 71), (4, 100)], "the global opacity is over them all");
    }
    #[test]
    fn a_right_click_on_the_onion_strip_opens_its_settings() {
        use crate::{areas::Side, prefs::Place};
        let mut d = Desk::new();
        assert_eq!(d.st.prefs.place(Side::Onion), Place::Closed);
        d.st.view.marks.clear();
        d.settle();
        let text = |d: &mut Desk, t: &str| {
            d.t += 0.016;
            let Desk { st, ws, b, t: time, .. } = d;
            let out = b.ctx.run(egui::RawInput { time: Some(*time), ..window(1400.0, 900.0, vec![]) }, |ctx| ws.show(ctx, st, &mut |_, _| {}));
            out.shapes.iter().find_map(|s| match &s.shape { egui::Shape::Text(x) if x.galley.text().contains(t) => Some(x.visual_bounding_rect().center()), _ => None })
        };
        // The strip is under the frame numbers, wherever the timeline is.
        let c = d.card(Side::Timeline);
        let mut at = None;
        for y in (c.min.y as i32..c.min.y as i32 + 120).step_by(8) {
            // Other strips have menus of their own.
            d = Desk::new();
            d.st.view.marks.clear();
            d.settle();
            let q = egui::pos2(c.center().x + 150.0, y as f32);
            d.run(vec![egui::Event::PointerMoved(q)]);
            d.press(q, egui::PointerButton::Secondary, true);
            d.press(q, egui::PointerButton::Secondary, false);
            d.settle();
            at = text(&mut d, "Onion skin settings");
            if at.is_some() { break }
        }
        let at = at.expect("the entry, over a frame that is off too");
        d.drag(at, at);
        assert!(d.st.sheet.onion_open.is_some());
        assert_eq!(d.st.prefs.place(Side::Onion), Place::Closed, "the graph alone, not the panel");
        d.settle();
        // The slider of the frame before, dragged down to its foot, then the number under it.
        let k = text(&mut d, "35%").expect("the opacity of the whole");
        assert!(text(&mut d, "Quick range").is_none(), "nothing but the graph");
        let card = egui::Rect::from_min_max(k - egui::vec2(310.0, 120.0), k);
        let mut hit = None;
        for x in (card.min.x as i32..card.center().x as i32).step_by(4) {
            let q = egui::pos2(x as f32, k.y - 75.0);
            d.drag(q, q + egui::vec2(0.0, 15.0));
            if let Some(m) = d.st.view.onion_levels.keys().next() { hit = Some((*m, q)); break }
        }
        let (m, q) = hit.expect("a slider");
        assert!(m < 0 && d.st.view.marks.contains(&m), "changing it shows it");
        let one = d.st.view.onion_levels[&m];
        d.drag(q, q + egui::vec2(0.0, -20.0));
        assert!(d.st.view.onion_levels[&m] > one, "up is more");
        assert_eq!(d.st.view.onion_levels.len(), 1, "the others stay");
        // The slider of the whole, at the left of its value.
        let x = k - egui::vec2(80.0, 0.0);
        d.drag(x, x + egui::vec2(20.0, 0.0));
        assert!(d.st.view.onion_opacity > 0.4, "{}", d.st.view.onion_opacity);
        // The whole settings are a panel of the Window menu.
        d.st.prefs.open(Side::Onion);
        d.settle();
        assert_eq!(d.st.prefs.place(Side::Onion), Place::Right);
        for t in ["Quick range", "Before tint"] { assert!(text(&mut d, t).is_some(), "{t}") }
    }
    /// The light table and the onion skins, drawn directly and through the effects.
    #[test]
    fn the_onion_skin_is_over_the_light_table_and_under_its_layer() {
        for fx in [false, true] {
            let (mut st, mut b) = view(LevelKind::Raster, Tool::Brush);
            st.add_layer(LevelKind::Raster);
            for c in 0..2 { for f in 0..2 { st.select_column(c); st.frame = f; st.project.new_drawing(c, f); b.go(&mut st, (-20.0, f as f32 * 40.0), (20.0, f as f32 * 40.0)) } }
            if fx {
                let o = st.obj;
                let k = crate::node_fx::all().into_iter().find(|k| k.spec().name.contains("Shadow")).unwrap();
                st.project.graph.add_fx(o, k);
            }
            (st.view.light, st.view.fx, st.view.onion_exposed, st.frame) = (true, false, true, 1);
            for _ in 0..3 { b.frame(&mut st, Editor::Viewport, vec![]) }
            let out = b.ctx.run(window(1200.0, 800.0, vec![]), |ctx| { egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| crate::areas::content(ui, Editor::Viewport, &mut st)); });
            // The veil is the one see-through white polygon; pictures are textured meshes.
            let list: Vec<&egui::Shape> = out.shapes.iter().map(|s| &s.shape).collect();
            let veil = list.iter().position(|s| matches!(s, egui::Shape::Path(p) if p.fill == egui::Color32::from_rgba_premultiplied(168, 168, 168, 168))).expect("the veil");
            let after: Vec<u8> = list[veil..].iter().filter_map(|s| match s { egui::Shape::Mesh(m) if m.vertices.len() == 4 && m.texture_id != egui::TextureId::default() => Some(m.vertices[0].color.a()), _ => None }).collect();
            assert_eq!(after, [89, 255], "fx {fx}: the onion skin, then the layer");
        }
    }
    #[test]
    fn exposed_onion_squares_toggle_drawings_on_the_ruler() {
        let (mut st, mut b) = (Studio::new(), Bench::new());
        (st.project.width, st.project.height) = (4, 4);
        for f in [0, 3, 5, 9, 12] { st.project.new_drawing(0, f); }
        st.view.onion_exposed = true;
        st.frame = 10;
        let dot = |f: usize| (392.0 + (f as f32 + 0.5) * 16.0, 34.0);
        let click = |st: &mut Studio, b: &mut Bench, f: usize| b.hold(st, dot(f), dot(f), 1, false);
        assert!(st.view.marks.contains(&-2));
        // Squares sit side by side around the playhead: the second drawing back is two slots left.
        click(&mut st, &mut b, 8);
        assert!(!st.view.marks.contains(&-2) && st.view.marks.contains(&-1) && st.view.marks.contains(&-3), "{:?}", st.view.marks);
        click(&mut st, &mut b, 8);
        assert!(st.view.marks.contains(&-2), "and back on");
        // A square beyond the drawings there are can still be set.
        let had = st.view.marks.contains(&3);
        click(&mut st, &mut b, 13);
        assert_eq!(st.view.marks.contains(&3), !had);
        assert_eq!(st.frame, 10, "squares never move the playhead");
        // Even on a scene of one frame.
        let (mut st, mut b) = (Studio::new(), Bench::new());
        st.view.onion_exposed = true;
        st.frame = 0;
        let had = st.view.marks.contains(&2);
        click(&mut st, &mut b, 2);
        assert_eq!(st.view.marks.contains(&2), !had, "a one-frame scene");
    }
    #[test]
    fn layers_select_reorder_and_rename() {
        let (mut st, mut b) = (Studio::new(), Bench::new());
        for _ in 0..3 { st.add_layer(LevelKind::Vector) }
        let objs: Vec<u32> = st.project.columns.iter().map(|c| c.obj).collect();
        // Rows go from the topmost layer down.
        let row = |col: usize| (250.0, 44.0 + (3 - col) as f32 * 32.0 + 16.0);
        let name = |col: usize| (150.0, row(col).1);
        b.hold(&mut st, name(1), name(1), 1, false);
        assert_eq!(st.col, 1, "a click on the name selects the row");
        let shift = |st: &mut Studio, b: &mut Bench, p: (f32, f32), m: Modifiers| for pressed in [true, false] {
            b.frame(st, Editor::Timeline, vec![egui::Event::PointerMoved(egui::pos2(p.0, p.1))]);
            let i = egui::RawInput { modifiers: m, ..window(1200.0, 800.0, vec![egui::Event::PointerButton { pos: egui::pos2(p.0, p.1), button: egui::PointerButton::Primary, pressed, modifiers: m }]) };
            b.t += 0.016;
            let i = egui::RawInput { time: Some(b.t), ..i };
            let _ = b.ctx.run(i, |ctx| { egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| crate::areas::content(ui, Editor::Timeline, st)); });
        };
        shift(&mut st, &mut b, name(3), Modifiers { ctrl: true, command: true, ..Default::default() });
        assert_eq!(timeline::selected_layers(&st), [objs[1], objs[3]]);
        shift(&mut st, &mut b, name(1), Modifiers::SHIFT);
        assert_eq!(timeline::selected_layers(&st), [objs[1], objs[2], objs[3]]);
        // A pen that slips as it taps with Ctrl.
        let ctrl = Modifiers { ctrl: true, command: true, ..Default::default() };
        let (a, z) = (egui::pos2(name(2).0, name(2).1 - 5.0), egui::pos2(name(2).0, name(2).1 + 5.0));
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: ctrl };
        for e in [vec![egui::Event::PointerMoved(a)], vec![button(a, true)], vec![egui::Event::PointerMoved(z)], vec![button(z, false)], vec![]] {
            b.t += 0.016;
            let i = egui::RawInput { modifiers: ctrl, time: Some(b.t), ..window(1200.0, 800.0, e) };
            let _ = b.ctx.run(i, |ctx| { egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| crate::areas::content(ui, Editor::Timeline, &mut st)); });
        }
        assert_eq!(timeline::selected_layers(&st), [objs[1], objs[3]]);
        for _ in 0..40 { b.frame(&mut st, Editor::Timeline, vec![]) }
        b.hold(&mut st, name(0), (name(3).0, name(3).1 - 10.0), 1, false);
        assert_eq!(st.project.columns.iter().map(|c| c.obj).collect::<Vec<_>>(), [objs[1], objs[2], objs[3], objs[0]], "dragged to the top");
        for _ in 0..40 { b.frame(&mut st, Editor::Timeline, vec![]) }
        for _ in 0..2 { b.hold(&mut st, name(2), name(2), 0, false) }
        b.frame(&mut st, Editor::Timeline, vec![]);
        b.frame(&mut st, Editor::Timeline, vec![egui::Event::Text("Ink".into())]);
        b.key(&mut st, Editor::Timeline, name(2), Key::Enter, Modifiers::NONE);
        assert!(st.project.name_of(objs[3]).contains("Ink"), "{}", st.project.name_of(objs[3]));
    }
    #[test]
    fn exposure_handle_scales_with_zoom() {
        for (cw, f) in [(12.0_f32, 2usize), (16.0, 2), (64.0, 2)] {
            let (mut st, mut b) = (Studio::new(), Bench::new());
            (st.project.width, st.project.height) = (4, 4);
            st.project.new_drawing(0, 0);
            st.project.new_drawing(0, 3);
            st.sheet.cell_w = cw;
            let x = |f: f32| 392.0 + f * cw;
            b.hold(&mut st, (x(f as f32 + 0.3), 58.0), (x(f as f32 + 0.3), 58.0), 1, false);
            for _ in 0..40 { b.frame(&mut st, Editor::Timeline, vec![]) }
            // Grab the handle at the end of the selected frame and stretch the hold by two frames.
            b.hold(&mut st, (x(f as f32 + 0.88), 58.0), (x(f as f32 + 2.88), 58.0), 0, false);
            assert_eq!(st.project.columns[0].raw(5), Some(2), "zoom {cw}");
        }
    }
    #[test]
    fn a_double_click_on_a_loop_opens_its_settings() {
        // On a looped frame, on a repetition, and outside.
        for (f, want) in [(1.5, Some((0, 0))), (4.5, Some((0, 0))), (30.5, None)] {
            let (mut st, mut b) = (Studio::new(), Bench::new());
            (st.project.width, st.project.height) = (4, 4);
            for i in 0..3 { st.project.new_drawing(0, i); }
            st.project.columns[0].add_loop(1, 2);
            st.project.columns[0].loops[0].iterations = 3;
            let q = (392.0 + f * 16.0, 58.0);
            b.hold(&mut st, q, q, 1, false);
            assert_eq!(st.sheet.loop_open, None, "one click only selects");
            b.hold(&mut st, q, q, 1, false);
            assert_eq!(st.sheet.loop_open, want, "frame {f}");
        }
    }
    #[test]
    fn a_key_drags_right_away_and_a_frame_after_a_hold() {
        let (mut st, mut b) = animated();
        b.hold(&mut st, key_at(5), key_at(5), 1, false);
        for _ in 0..40 { b.frame(&mut st, Editor::Timeline, vec![]) }
        b.hold(&mut st, key_at(5), key_at(8), 0, false);
        assert_eq!(frames_of(&st), [0.0, 8.0, 10.0], "a selected key follows at once");
        for _ in 0..40 { b.frame(&mut st, Editor::Timeline, vec![]) }
        st.sheet.sel = None;
        st.sheet.keys.clear();
        b.hold(&mut st, (key_at(8).0, 52.0), (key_at(6).0, 52.0), 20, false);
        assert_eq!(frames_of(&st), [0.0, 6.0, 10.0], "holding an unselected frame picks it up too");
    }

    // ---- timeline: select, then hold, then drag
    impl Bench {
        /// Press, wait, move, release. Positions are frames on the top row of the timeline.
        fn hold(&mut self, st: &mut Studio, from: (f32, f32), to: (f32, f32), wait: usize, escape: bool) { self.hold_in(st, Editor::Timeline, from, to, wait, escape) }
        fn hold_in(&mut self, st: &mut Studio, t: Editor, from: (f32, f32), to: (f32, f32), wait: usize, escape: bool) {
            let ev = |p: (f32, f32), pressed| egui::Event::PointerButton { pos: egui::pos2(p.0, p.1), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            self.frame(st, t, vec![]);
            self.frame(st, t, vec![egui::Event::PointerMoved(egui::pos2(from.0, from.1))]);
            self.frame(st, t, vec![ev(from, true)]);
            for _ in 0..wait { self.frame(st, t, vec![]) }
            for i in 1..=6 {
                let k = i as f32 / 6.0;
                self.frame(st, t, vec![egui::Event::PointerMoved(egui::pos2(from.0 + (to.0 - from.0) * k, from.1 + (to.1 - from.1) * k))]);
            }
            if escape { self.frame(st, t, vec![egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]) }
            self.frame(st, t, vec![ev(to, false)]);
            self.frame(st, t, vec![]);
        }
    }
    /// Frame f (0-based) on the key line of the only layer.
    fn key_at(f: usize) -> (f32, f32) { (392.0 + (f as f32 + 0.5) * 16.0, 44.0 + 32.0 - 8.5) }
    fn animated() -> (Studio, Bench) {
        let mut st = Studio::new();
        let o = st.obj;
        for (f, v) in [(0.0, 0.0), (5.0, 50.0), (10.0, 100.0)] { st.project.object_mut(o).unwrap().channels[POS_X].set_key(f, v); }
        (st, Bench::new())
    }
    fn frames_of(st: &Studio) -> Vec<f32> { st.project.object(st.project.columns[0].obj).unwrap().channels[POS_X].keys.iter().map(|k| k.frame).collect() }
    #[test]
    fn long_press_moves_the_selected_key() {
        let (mut st, mut b) = animated();
        b.hold(&mut st, key_at(5), key_at(5), 1, false);
        assert_eq!(st.sheet.keys.len(), 1, "a click selects the key");
        assert_eq!(frames_of(&st), [0.0, 5.0, 10.0], "and moves nothing");
        b.hold(&mut st, key_at(5), key_at(8), 20, false);
        assert_eq!(frames_of(&st), [0.0, 8.0, 10.0]);
        assert_eq!(st.project.object(st.obj).unwrap().channels[POS_X].keys[1].value, 50.0);
        b.hold(&mut st, key_at(8), key_at(3), 20, true);
        assert_eq!(frames_of(&st), [0.0, 8.0, 10.0], "Escape cancels");
        b.hold(&mut st, key_at(8), key_at(10), 20, false);
        assert_eq!(frames_of(&st), [0.0, 10.0], "a key dropped on another replaces it");
    }
    #[test]
    fn a_quick_drag_selects_instead_of_moving() {
        let (mut st, mut b) = animated();
        let row = |f: usize| (key_at(f).0, 52.0);
        b.hold(&mut st, row(0), row(11), 0, false);
        assert_eq!(frames_of(&st), [0.0, 5.0, 10.0]);
        assert_eq!(st.sheet.keys.len(), 3, "a range selects its keys");
        b.hold(&mut st, key_at(5), key_at(9), 20, false);
        assert_eq!(frames_of(&st), [4.0, 9.0, 14.0], "the whole selection moves together");
        b.hold(&mut st, key_at(9), key_at(0), 20, false);
        assert_eq!(frames_of(&st), [0.0, 5.0, 10.0], "and stops at the first frame");
    }
    #[test]
    fn long_press_on_frames_moves_drawings_and_keys() {
        let (mut st, mut b) = animated();
        (st.project.width, st.project.height) = (4, 4);
        for f in [0, 5, 10] { st.project.new_drawing(0, f); }
        let row = |f: usize| (key_at(f).0, 52.0);
        b.hold(&mut st, row(5), row(6), 0, false);
        b.hold(&mut st, row(5), row(7), 20, false);
        assert_eq!(frames_of(&st), [0.0, 7.0, 10.0]);
        let c = &st.project.columns[0];
        assert_eq!((c.raw(0), c.raw(5), c.raw(7), c.raw(10)), (Some(1), None, Some(2), Some(3)), "other drawings stay where they are");
    }
    #[test]
    fn selected_frames_move_at_once_in_both_sheets() {
        // Frame f of the only layer, in each sheet.
        for (tab, cell) in [(Editor::Timeline, Box::new(|f: usize| (key_at(f).0, 52.0_f32)) as Box<dyn Fn(usize) -> (f32, f32)>), (Editor::Xsheet, Box::new(|f: usize| (100.0_f32, 114.0 + 25.6 * f as f32)))] {
            let (mut st, mut b) = animated();
            (st.project.width, st.project.height) = (4, 4);
            for f in [0, 5, 10] { st.project.new_drawing(0, f); }
            // A click selects the frame (and its key)...
            b.hold_in(&mut st, tab, cell(5), cell(5), 0, false);
            assert_eq!(st.sheet.sel.map(|s| (s.a, s.b)), Some((5, 5)), "{tab:?}");
            // ...and a drag on it moves it with no wait at all.
            b.hold_in(&mut st, tab, cell(5), cell(7), 0, false);
            let c = &st.project.columns[0];
            assert_eq!((c.raw(5), c.raw(7)), (None, Some(2)), "{tab:?}: the drawing moved with the pointer");
            assert_eq!(frames_of(&st), [0.0, 7.0, 10.0], "{tab:?}: and its key");
            // A click without moving only selects.
            b.hold_in(&mut st, tab, cell(0), cell(0), 0, false);
            assert_eq!(st.sheet.sel.map(|s| (s.a, s.b)), Some((0, 0)), "{tab:?}");
            assert_eq!(st.project.columns[0].raw(0), Some(1));
            // A quick drag from a frame not selected selects a range, as before.
            b.hold_in(&mut st, tab, cell(1), cell(3), 0, false);
            assert_eq!(st.sheet.sel.map(|s| (s.a, s.b)), Some((1, 3)), "{tab:?}");
            assert_eq!(frames_of(&st), [0.0, 7.0, 10.0]);
        }
    }
    #[test]
    fn keys_behind_the_layer_list_are_not_grabbed_through_it() {
        let (mut st, mut b) = animated();
        b.hold(&mut st, (100.0, 60.0), (160.0, 60.0), 20, false);
        assert_eq!(frames_of(&st), [0.0, 5.0, 10.0]);
        let w = st.prefs.layers;
        b.hold(&mut st, (w - 3.0, 400.0), (w + 120.0, 400.0), 0, false);
        assert!((st.prefs.layers - w - 120.0).abs() < 8.0, "its right edge resizes it: {}", st.prefs.layers);
    }

    // ---- per-page layouts, cards, dialogs, media
    impl Desk {
        fn card(&self, s: crate::areas::Side) -> egui::Rect { self.ws.cards.iter().find(|c| c.0 == s).unwrap_or_else(|| panic!("{s:?}")).2 }
        fn settle(&mut self) { for _ in 0..8 { self.run(vec![]) } }
    }
    /// Projects in the states that break things: empty, one frame, many layers, odd selections.
    fn awkward_projects() -> Vec<(&'static str, Studio)> {
        let mut out = vec![];
        let mut st = Studio::new();
        while !st.project.columns.is_empty() { st.project.remove_column(0) }
        (st.col, st.frame) = (0, 0);
        out.push(("no layers", st));
        let st = Studio::new();
        out.push(("one frame", st));
        let mut st = Studio::new();
        (st.project.width, st.project.height) = (64, 36);
        for k in [LevelKind::Vector, LevelKind::Toonz, LevelKind::Raster] { st.add_layer(k) }
        for c in 0..st.project.columns.len() { for f in [0, 2, 3, 7] { st.project.new_drawing(c, f); } }
        let o = st.obj;
        for (f, v) in [(0.0, 0.0), (6.0, 30.0)] { st.project.object_mut(o).unwrap().channels[POS_X].set_key(f, v); }
        st.view.onion = true;
        st.view.onion_exposed = true;
        st.view.marks.extend([-3, -2, -1, 1, 2, 3]);
        st.sheet.sel = Some(crate::timeline::Sel { col: 0, to: 3, a: 1, b: 5 });
        st.frame = 5;
        out.push(("many layers", st));
        // Stale state: a selection, a column and a frame past what exists.
        let mut st = Studio::new();
        st.sheet.sel = Some(crate::timeline::Sel { col: 7, to: 2, a: 40, b: 3 });
        st.view.onion = true;
        st.view.onion_exposed = true;
        st.view.marks.extend([-30, 30]);
        st.frame = 500;
        out.push(("stale", st));
        // Broken views: a graph framed at NaN, zero or astronomically far, cells of no width.
        for (name, c, sc, cw) in [("NaN view", (f32::NAN, 0.0), (f32::NAN, f32::INFINITY), f32::NAN),
                                  ("flat view", (0.0, 0.0), (0.0, -1.0), 0.0),
                                  ("far view", (1e30, -1e30), (1e-30, 1e30), 1e9)] {
            let mut st = Studio::new();
            let o = st.obj;
            for (f, v) in [(0.0, 0.0), (1e7, 1e20)] { st.project.object_mut(o).unwrap().channels[POS_X].set_key(f, v); }
            (st.curves.center, st.curves.scale, st.sheet.cell_w) = (c, sc, cw);
            out.push((name, st));
        }
        out
    }
    #[test]
    fn switching_pages_and_using_animate_never_panics() {
        for (name, st) in awkward_projects() {
            let mut d = Desk::new();
            d.st = st;
            for round in 0..3 {
                for e in [Editor::Timeline, Editor::Graph, Editor::Xsheet, Editor::Nodes, Editor::Graph, Editor::Viewport, Editor::Graph] {
                    d.ws.focus(e, &mut d.st);
                    for _ in 0..3 { d.run(vec![]) }
                    if e == Editor::Graph {
                        // Sweep the page: hovering, clicks, drags, the wheel, right-clicks.
                        for y in (20..900).step_by(90) {
                            for x in (20..1400).step_by(110) {
                                let p = egui::pos2(x as f32, y as f32);
                                d.run(vec![egui::Event::PointerMoved(p)]);
                                if (x + y + round * 37) % 3 == 0 { d.drag(p, p + egui::vec2(37.0, 23.0)) }
                                if (x * 7 + y) % 5 == 0 { d.run(vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, -2.0), modifiers: Modifiers::NONE }]) }
                            }
                        }
                        d.press(egui::pos2(700.0, 600.0), egui::PointerButton::Secondary, true);
                        d.press(egui::pos2(700.0, 600.0), egui::PointerButton::Secondary, false);
                        d.run(vec![]);
                        d.key(Key::Escape, Modifiers::NONE);
                    }
                }
            }
            eprintln!("{name}: fine");
        }
    }
    #[test]
    fn cards_are_separate_and_share_one_width() {
        use crate::areas::Side;
        let mut d = Desk::arranged();
        d.settle();
        let (a, b) = (d.card(Side::Color), d.card(Side::Brushes));
        assert!(b.min.y - a.max.y >= 6.0, "a visible gap: {a:?} {b:?}");
        assert_eq!((a.min.x, a.max.x), (b.min.x, b.max.x));
        // Either card's edge resizes both.
        for s in [Side::Color, Side::Brushes] {
            let r = d.card(s);
            let e = egui::pos2(r.max.x - 2.0, r.center().y);
            d.drag(e, e + egui::vec2(24.0, 0.0));
            d.settle();
            let (a, b) = (d.card(Side::Color), d.card(Side::Brushes));
            assert!((a.width() - r.width() - 24.0).abs() < 4.0 && a.width() == b.width(), "{s:?} {a:?} {b:?}");
        }
        let right = d.card(Side::Scene).width();
        assert_eq!(right, 286.0, "the other stack keeps its width");
        // The bottom edge of a card trades height with the next one.
        let (a, b) = (d.card(Side::Color), d.card(Side::Brushes));
        let e = egui::pos2(a.center().x, a.max.y - 3.0);
        d.drag(e, e - egui::vec2(0.0, 50.0));
        d.settle();
        let (a2, b2) = (d.card(Side::Color), d.card(Side::Brushes));
        assert!((a.height() - a2.height() - 50.0).abs() < 4.0 && (b2.height() - b.height() - 50.0).abs() < 4.0, "{a2:?} {b2:?}");
    }
    #[test]
    fn the_wheel_scrolls_only_the_card_under_it() {
        use crate::areas::Side;
        let mut d = Desk::arranged();
        d.settle();
        let offset = |d: &Desk, s: Side| d.ws.scrolls.get(&s).copied().unwrap_or(0.0);
        let at = d.card(Side::Scene).center();
        let cards = d.ws.cards.clone();
        d.run(vec![egui::Event::PointerMoved(at)]);
        for _ in 0..6 { d.run(vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -40.0), modifiers: Modifiers::NONE }]) }
        d.settle();
        assert!(offset(&d, Side::Scene) > 10.0 && offset(&d, Side::Properties) == 0.0 && offset(&d, Side::Color) == 0.0);
        assert_eq!(cards, d.ws.cards, "no card moves");
    }
    #[test]
    fn pages_are_changed_with_a_right_click() {
        use crate::prefs::Kind;
        let mut d = Desk::new();
        let click = |d: &mut Desk, q: egui::Pos2, button: egui::PointerButton| {
            d.run(vec![egui::Event::PointerMoved(q)]);
            for pressed in [true, false] { d.run(vec![egui::Event::PointerButton { pos: q, button, pressed, modifiers: Modifiers::NONE }]) }
            for _ in 0..25 { d.run(vec![]) }
        };
        // The button of a page, and a line of its menu, found by its text.
        let tab = |d: &Desk, i: usize| { let p = d.plan(); egui::pos2(p.modes.min.x + 5.0 + (p.tab + 4.0) * i as f32 + p.tab / 2.0, p.modes.center().y) };
        let line = |d: &mut Desk, i: usize, t: &str| {
            let q = tab(d, i);
            click(d, q, egui::PointerButton::Secondary);
            let q = d.find(t).unwrap_or_else(|| panic!("no {t} in the menu"));
            click(d, q, egui::PointerButton::Primary);
        };
        let names = |d: &Desk| d.st.prefs.pages.iter().map(|l| l.name.clone()).collect::<Vec<_>>();
        line(&mut d, 1, "Duplicate");
        assert_eq!((names(&d)[2].as_str(), d.st.prefs.page), ("Xsheet 2", 2));
        line(&mut d, 2, "Rename");
        assert!(d.ws.rename.is_some());
        d.key(Key::A, Modifiers::COMMAND);
        d.run(vec![egui::Event::Text("Bed".into())]);
        d.key(Key::Enter, Modifiers::NONE);
        assert_eq!((names(&d)[2].as_str(), &d.ws.rename), ("Bed", &None));
        line(&mut d, 2, "Delete");
        assert_eq!((names(&d), d.st.prefs.page), (vec!["Draw".into(), "Xsheet".into(), "Animate".into(), "Compose".into()], 2));
        line(&mut d, 0, "Bring back Bed");
        assert_eq!((names(&d)[2].as_str(), d.st.prefs.page), ("Bed", 2));
        // Dragged along the bar: Bed to the first place, then back. A drag does not open the page.
        d.key(Key::F1, Modifiers::NONE);
        for _ in 0..25 { d.run(vec![]) }
        let (a, z) = (tab(&d, 2), tab(&d, 0));
        d.drag(a, z);
        // Let go, it glides to its place, and nothing stays lit where it was taken.
        for _ in 0..25 { d.run(vec![]) }
        assert!(d.ws.at_rest(1), "the bar is still moving, or a button is lit: {}", d.ws.bar());
        assert_eq!((names(&d), d.st.prefs.page), (vec!["Bed".into(), "Draw".into(), "Xsheet".into(), "Animate".into(), "Compose".into()], 1));
        d.drag(z, a);
        for _ in 0..25 { d.run(vec![]) }
        assert_eq!((names(&d)[2].as_str(), d.st.prefs.page, d.st.prefs.cur().kind), ("Bed", 0, Kind::Draw));
        // A new page says what it is based on, and is named at once.
        let q = tab(&d, 0);
        click(&mut d, q, egui::PointerButton::Secondary);
        assert!(d.find("Based on the viewport").is_some(), "the menu says what the page is based on");
        let q = d.find("Add a page").unwrap();
        click(&mut d, q, egui::PointerButton::Primary);
        let q = d.find("Based on the compositor").unwrap();
        click(&mut d, q, egui::PointerButton::Primary);
        d.run(vec![egui::Event::Text("Night".into())]);
        d.key(Key::Enter, Modifiers::NONE);
        assert_eq!((names(&d)[5].as_str(), d.st.prefs.page, d.st.prefs.cur().kind), ("Night", 5, Kind::Compositor));
        // The keys follow the pages, wherever they are.
        d.key(Key::F3, Modifiers::NONE);
        assert_eq!((d.st.prefs.page, d.st.prefs.cur().kind), (3, Kind::Animate));
        // Hidden from the menu of another page, then shown again; the menu stays open meanwhile.
        let q = tab(&d, 0);
        click(&mut d, q, egui::PointerButton::Secondary);
        let q = d.find("Show / hide").unwrap();
        click(&mut d, q, egui::PointerButton::Primary);
        for hidden in [true, false] {
            let q = d.find("Compose").unwrap();
            click(&mut d, q, egui::PointerButton::Primary);
            assert_eq!((d.st.prefs.pages[4].hidden, d.st.prefs.tabs().len()), (hidden, if hidden { 5 } else { 6 }));
        }
        d.key(Key::Escape, Modifiers::NONE);
        line(&mut d, 0, "Delete");
        d.key(Key::F1, Modifiers::NONE);
        assert_eq!(d.st.prefs.cur().kind, Kind::Animate, "no Draw page any more");
    }
    #[test]
    fn arranging_a_page_leaves_the_others_alone() {
        use crate::{areas::Side, prefs::Place};
        let mut d = Desk::arranged();
        let draw = d.st.prefs.pages[0].clone();
        d.key(Key::F3, Modifiers::NONE);
        d.settle();
        assert_eq!(d.st.prefs.page, crate::prefs::ANIMATE);
        let (a, c) = (title(&d, Side::Properties), d.plan().free.center());
        d.drag(a, c);
        assert_eq!(d.st.prefs.place(Side::Properties), Place::Float);
        d.key(Key::F1, Modifiers::NONE);
        d.settle();
        assert_eq!((d.st.prefs.place(Side::Properties), &d.st.prefs.pages[0]), (Place::Right, &draw));
        d.key(Key::F3, Modifiers::NONE);
        assert_eq!(d.st.prefs.place(Side::Properties), Place::Float, "and it is still floating there");
    }
    #[test]
    fn stacks_reach_the_timeline_whatever_changes() {
        use crate::areas::Side;
        let mut d = Desk::arranged();
        let check = |d: &mut Desk, what: &str| {
            for _ in 0..12 { d.run(vec![]) }
            for right in [false, true] {
                let col = if right { d.plan().right } else { d.plan().left };
                let list = d.st.prefs.list(right).to_vec();
                let (a, b) = (d.card(list[0]), d.card(*list.last().unwrap()));
                assert!((a.min.y - col.min.y).abs() < 1.0 && (b.max.y - col.max.y).abs() < 1.0, "{what}, right {right}: {a:?} to {b:?} in {col:?}");
            }
        };
        check(&mut d, "at first");
        for on in [true, false, true] { d.st.prefs.color_advanced = on; check(&mut d, "advanced or simple") }
        for h in [170.0, 420.0, 300.0] { d.st.prefs.now().bottom = h; check(&mut d, "another height") }
        d.st.prefs.color_reference = false;
        check(&mut d, "no reference");
        d.st.prefs.fold(Side::Color);
        check(&mut d, "folded above");
        d.st.prefs.close(Side::Brushes);
        d.st.prefs.fold(Side::Color);
        check(&mut d, "alone");
    }
    #[test]
    fn many_cards_never_overlap() {
        use crate::areas::Side;
        let mut d = Desk::new();
        for s in Side::ALL { d.st.prefs.assign(s, true, None) }
        d.settle();
        let l: Vec<egui::Rect> = d.ws.cards.iter().map(|c| c.2).collect();
        assert_eq!(l.len(), Side::ALL.len());
        for w in l.windows(2) { assert!(w[1].min.y >= w[0].max.y + 6.0, "{w:?}") }
        assert!(l.last().unwrap().max.y <= d.plan().right.max.y + 0.5);
    }
    #[test]
    fn unsaved_changes_are_asked_about() {
        let mut d = Desk::new();
        d.st.guard(Then::Quit);
        assert!(d.st.quit, "nothing to save: quits at once");
        d.st.quit = false;
        d.st.add_layer(LevelKind::Vector);
        d.st.guard(Then::Quit);
        d.settle();
        assert!(d.st.ask.is_some() && !d.st.quit && d.st.modal());
        // Nothing behind the dialog reacts.
        let (c, n) = (d.plan().free.center(), d.st.project.clone());
        d.drag(c - egui::vec2(0.0, 200.0), c - egui::vec2(60.0, 200.0));
        assert!(d.st.project == n && d.st.ask.is_some());
        d.key(Key::Escape, Modifiers::NONE);
        assert!(d.st.ask.is_none() && !d.st.quit, "Escape cancels");
        d.st.guard(Then::Quit);
        d.settle();
        // Buttons sit at the bottom right: Cancel, Don't Save, Save.
        let r = d.b.ctx.data(|x| x.get_temp::<(f32, u64)>(egui::Id::new(("modal", "unsaved")))).unwrap().0;
        let y = 450.0 + r / 2.0 - 20.0 - 17.0;
        let at = egui::pos2(700.0 + 220.0 - 22.0 - 84.0 - 8.0 - 40.0, y);
        d.drag(at, at);
        assert!(d.st.quit && d.st.ask.is_none(), "Don't Save goes on");
    }
    /// Work done, the app killed, the copy opened at the next launch and saved.
    #[test]
    fn work_is_recovered_after_a_crash() {
        let home = std::env::temp_dir().join(format!("aninim-recover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let scene = home.join("scene.anm");
        let copy = |st: &mut Studio| {
            assert!(st.autosave(0.0, false).is_some_and(|s| s > 1.0), "counting from the first change");
            assert_eq!(st.autosave(500.0, true), Some(0.5), "not during a stroke");
            for i in 0..2000 { st.autosave(501.0 + i as f64, false); if st.auto.last.is_some() { return } std::thread::sleep(std::time::Duration::from_millis(5)) }
            panic!("no copy: {}", st.status);
        };
        let mut st = Studio::new();
        std::fs::create_dir_all(&home).unwrap();
        io::save(&st.project, &scene).unwrap();
        st.load(scene.clone());
        st.auto.start(home.join("autosave"));
        let on_disk = std::fs::read(&scene).unwrap();
        st.add_layer(LevelKind::Vector);
        st.view.grid = true;
        let (n, before) = (st.project.columns.len(), st.project.clone());
        copy(&mut st);
        assert!(st.project == before && st.project != st.saved, "the scene and its unsaved mark are left alone");
        assert_eq!(std::fs::read(&scene).unwrap(), on_disk, "nor is its file written");
        drop(st);

        // The next launch offers it, over the splash screen.
        let mut d = Desk::new();
        d.st.auto.start(home.join("autosave"));
        assert_eq!(d.st.auto.found.len(), 1);
        d.st.setup = Some(Setup::of(&d.st.project, Purpose::Splash));
        d.st.recover = true;
        d.settle();
        assert!(d.st.modal());
        d.key(Key::Escape, Modifiers::NONE);
        assert!(!d.st.recover && d.st.auto.found.len() == 1 && d.st.setup.is_some(), "Escape keeps the copy for later");
        let f = d.st.auto.found[0].clone();
        d.st.guard(Then::Recover(f));
        let st = &mut d.st;
        assert_eq!((st.project.columns.len(), st.path.clone(), st.view.grid), (n, Some(scene.clone()), true));
        assert!(st.project != st.saved && st.setup.is_none() && st.auto.found.is_empty() && st.auto.last.is_some());
        assert!(st.save(false));
        assert!(st.auto.last.is_none() && io::load(&scene).unwrap().columns.len() == n);
        st.auto.close();
        assert_eq!(std::fs::read_dir(home.join("autosave")).unwrap().count(), 0);

        // Turned off, nothing is written.
        st.prefs.autosave = false;
        st.add_layer(LevelKind::Raster);
        assert_eq!((st.autosave(9000.0, false), st.autosave(9900.0, false)), (None, None));
        std::fs::remove_dir_all(home).unwrap();
    }
    #[test]
    fn documents_are_created_and_edited() {
        let mut d = Desk::new();
        let s = Setup { w: 1080, h: 1920, fps: 12.0, profile: Profile::Linear, ..Setup::of(&d.st.project, Purpose::Splash) };
        d.st.setup = Some(s.clone());
        d.settle();
        assert!(d.st.setup.is_some() && d.st.modal());
        d.st.create(&s);
        d.st.setup = None;
        assert_eq!((d.st.project.width, d.st.project.height, d.st.project.fps, d.st.project.profile), (1080, 1920, 12.0, Profile::Linear));
        assert!(d.st.untouched());
        d.st.setup_document();
        d.settle();
        let before = d.st.project.clone();
        d.key(Key::Escape, Modifiers::NONE);
        assert!(d.st.setup.is_none() && d.st.project == before, "Escape changes nothing");
        let old = serde_json::to_string(&Project::new()).unwrap().replace(",\"profile\":\"Srgb\",\"sounds\":[]", "").replace(",\"clip\":null", "");
        assert!(!old.contains("profile") && !old.contains("clip") && serde_json::from_str::<Project>(&old).is_ok(), "older scenes still load");
    }
    #[test]
    fn layers_parented_together_follow_the_parent_from_where_they_are() {
        let mut st = Studio::new();
        for _ in 0..2 { st.add_layer(LevelKind::Raster) }
        let ids: Vec<u32> = st.project.columns.iter().map(|c| c.obj).collect();
        let (parent, kids) = (ids[2], [ids[0], ids[1]]);
        st.project.object_mut(kids[1]).unwrap().channels[POS_X].set_key(0.0, 30.0);
        st.project.object_mut(parent).unwrap().channels[POS_X].set_key(0.0, 10.0);
        st.project.object_mut(parent).unwrap().channels[POS_X].set_key(10.0, 60.0);
        st.project.object_mut(parent).unwrap().channels[OPACITY].set_key(0.0, 20.0);
        let at = |st: &Studio, o: u32, f: f32| st.project.world(o, f).apply(0.0, 0.0).0;
        let before = [at(&st, kids[0], 0.0), at(&st, kids[1], 0.0)];
        timeline::parent_all(&mut st, &kids, Some(parent));
        for (i, k) in kids.iter().enumerate() {
            assert!((at(&st, *k, 0.0) - before[i]).abs() < 1e-3, "stays where it was");
            assert!((at(&st, *k, 10.0) - before[i] - 50.0).abs() < 1e-3, "then moves with the parent");
            assert!((st.project.opacity(*k, 0.0) - 1.0).abs() < 1e-6, "not faded with it");
        }
        // The keys stay on the parent: the children have none of them.
        assert!(st.project.object(kids[0]).unwrap().channels.iter().all(|c| c.keys.len() <= 1));
        // No loops: the parent cannot follow its child.
        timeline::parent_all(&mut st, &[parent], Some(kids[0]));
        assert!(st.status.contains("loop") && st.project.object(parent).unwrap().parent.is_none());
        timeline::parent_all(&mut st, &kids, None);
        assert!(kids.iter().all(|k| st.project.object(*k).unwrap().parent.is_none()));
    }
    #[test]
    fn a_scene_reopens_with_the_brush_it_was_left_with() {
        let mut st = Studio::new();
        let (a, b) = (1.min(st.brushes.len() - 1), 2.min(st.brushes.len() - 1));
        assert!(st.brushes[a].name != st.brushes[b].name);
        let erase = |st: &mut Studio, i: usize| { st.set_tool(Tool::Eraser); st.pick_brush(i); st.set_tool(Tool::Brush) };
        st.pick_brush(a);
        erase(&mut st, b);
        st.keep_scene();
        let saved = st.project.clone();
        st.pick_brush(0);
        erase(&mut st, 0);
        st.project = saved.clone();
        st.restore_scene();
        assert_eq!((st.brush, st.rubber), (a, b), "from the file");
        // Closed later without saving, with another brush: this computer remembers it.
        st.path = Some(std::path::PathBuf::from("Z:/scenes/shot.anm"));
        st.pick_brush(b);
        erase(&mut st, a);
        st.note_brush();
        st.pick_brush(0);
        erase(&mut st, 0);
        st.project = saved;
        st.restore_scene();
        assert_eq!((st.brush, st.rubber), (b, a));
        st.note_brush();
        assert_eq!((st.prefs.scene_brushes.len(), st.prefs.scene_erasers.len()), (1, 1));
        // A scene saved before the eraser had its own: the eraser keeps the one it has.
        st.path = None;
        st.project.scene.eraser_brush = None;
        st.restore_scene();
        assert_eq!((st.brush, st.rubber), (a, a));
    }
    #[test]
    fn loops_are_stretched_from_their_grips_on_the_timeline() {
        let (mut st, mut b) = (Studio::new(), Bench::new());
        (st.project.width, st.project.height) = (8, 8);
        for f in 0..4 { st.project.new_drawing(0, f); }
        st.project.columns[0].add_loop(1, 2);
        // Frames 1-2 looped, repeated on 3-6. `edge(n)`: the line after n frames, on the layer.
        let edge = |n: usize| 392.0 + n as f32 * 16.0;
        let mid = |f: usize| (edge(f) + 8.0, 60.0);
        let lp = |st: &Studio| st.project.columns[0].loops[0].clone();
        b.drag(&mut st, Editor::Timeline, (edge(7) - 2.0, 60.0), mid(5));
        assert_eq!((lp(&st).virtual_len(), lp(&st).label()), (3, "2x+1".to_string()), "the repetitions stop on the frame they are dragged to");
        b.drag(&mut st, Editor::Timeline, (edge(6) + 2.0, 60.0), mid(8));
        assert_eq!(lp(&st).virtual_len(), 6);
        // The looped frames, from either end.
        b.drag(&mut st, Editor::Timeline, (edge(3) - 2.0, 60.0), mid(3));
        assert_eq!((lp(&st).start, lp(&st).end), (1, 3));
        b.drag(&mut st, Editor::Timeline, (edge(1) + 2.0, 60.0), mid(0));
        assert_eq!((lp(&st).start, lp(&st).end), (0, 3));
        assert_eq!(st.sheet.loop_open, None, "a loop changed by hand does not open its settings");
        // No repetition left: just past the end makes them again, just inside moves the end.
        st.project.columns[0].loops[0].set_repeat(0);
        b.drag(&mut st, Editor::Timeline, (edge(4) + 3.0, 60.0), mid(5));
        assert_eq!((lp(&st).end, lp(&st).virtual_len()), (3, 2));
        // The button is the last of the exposure tools, and can be hidden like them.
        assert!(!st.prefs.hidden_exposure.iter().any(|h| h == timeline::LOOP));
    }
    #[test]
    fn a_video_is_one_locked_unit_on_the_timeline() {
        let (mut st, mut b) = (Studio::new(), Bench::new());
        st.project.remove_column(0);
        let c = st.project.add_video("shot", media::Clip { path: "Z:/none.mp4".into(), start: 2, seconds: 0.5, w: 1280, h: 720 });
        st.project.add_sound("shot", "Z:/none.mp4".into(), 2, 0.5);
        st.select_column(c);
        assert!(st.active_kind().is_none() && !Tool::Brush.works_on(st.active_kind()));
        let x = |f: usize| (392.0 + (f as f32 + 0.5) * 16.0, 60.0);
        b.drag(&mut st, Editor::Timeline, x(5), x(9));
        assert_eq!(st.project.columns[c].clip.as_ref().unwrap().start, 6, "dragging moves the whole clip");
        assert!(st.sheet.sel.is_none() && st.project.columns[c].cells.is_empty());
        let s = |f: usize| (x(f).0, 92.0);
        b.drag(&mut st, Editor::Timeline, s(5), s(8));
        assert_eq!(st.project.sounds[0].start, 5, "and its sound moves on its own track");
        for e in [Editor::Timeline, Editor::Xsheet, Editor::Viewport] { b.drag(&mut st, e, (500.0, 400.0), (560.0, 420.0)) }
        timeline::new_drawing(&mut st);
        timeline::duplicate(&mut st);
        st.sheet.sel = Some(crate::timeline::Sel { col: c, to: c, a: 6, b: 8 });
        timeline::delete(&mut st);
        timeline::make_loop(&mut st);
        let col = &st.project.columns[c];
        assert!(col.cells.is_empty() && col.loops.is_empty() && st.project.levels[&col.level].drawings.is_empty(), "nothing can draw on it");
        crate::dialogs::ask_apply(&mut st, c);
        assert!(st.dialog());
    }
    #[test]
    fn images_import_centred_into_consecutive_frames() {
        let d = std::env::temp_dir().join(format!("t2rs-import-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut pm = crate::node_fx::blank(40, 10);
        pm.fill(tiny_skia::Color::from_rgba8(10, 20, 200, 255));
        let f: Vec<PathBuf> = ["a.png", "b.png"].iter().map(|n| d.join(n)).collect();
        for f in &f { pm.save_png(f).unwrap() }
        let mut st = Studio::new();
        (st.project.width, st.project.height) = (20, 20);
        st.add_layer(LevelKind::Vector);
        st.import(&f);
        let c = &st.project.columns[st.col];
        assert!(st.project.columns.len() == 3 && c.raw(0) == Some(1) && c.raw(1) == Some(2), "a raster layer is added when needed: {}", st.status);
        let out = crate::render::render_frame(&st.project, 1, 1.0, false);
        assert!(out.pixel(1, 10).unwrap().alpha() == 255 && out.pixel(10, 4).unwrap().alpha() == 0, "reduced to fit, keeping its shape");
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn the_light_table_only_changes_the_viewer() {
        let mut d = Desk::new();
        d.st.add_layer(LevelKind::Vector);
        let (p, out) = (d.st.project.clone(), crate::render::render_frame(&d.st.project, 0, 0.1, true));
        d.st.view.light = true;
        d.settle();
        assert!(d.st.project == p && crate::render::render_frame(&d.st.project, 0, 0.1, true) == out);
    }
    #[test]
    fn the_preview_is_resized_by_its_corner() {
        let mut d = Desk::new();
        d.ws.focus(Editor::Nodes, &mut d.st);
        d.settle();
        let w = d.st.prefs.preview;
        let p = d.plan();
        let corner = egui::pos2(p.free.max.x - w + 6.0, p.free.min.y + w * 9.0 / 16.0 - 6.0);
        d.drag(corner, corner - egui::vec2(60.0, 0.0));
        assert!((d.st.prefs.preview - w - 60.0).abs() < 12.0, "{}", d.st.prefs.preview);
    }
    #[test]
    fn the_xsheet_shows_its_grid_without_layers() {
        let mut d = Desk::new();
        d.st.project.remove_column(0);
        let lines = |d: &mut Desk| {
            let out = d.b.ctx.run(window(1200.0, 800.0, vec![]), |ctx| { egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| crate::areas::content(ui, Editor::Xsheet, &mut d.st)); });
            out.shapes.iter().filter(|s| matches!(s.shape, egui::Shape::LineSegment { .. })).count()
        };
        lines(&mut d);
        assert!(lines(&mut d) > 100);
    }

    #[test]
    fn layers_are_dragged_in_and_out_of_groups() {
        let (mut st, mut b) = (Studio::new(), Bench::new());
        for _ in 0..2 { st.add_layer(LevelKind::Vector) }
        let o: Vec<u32> = st.project.columns.iter().map(|c| c.obj).collect();
        st.select_column(1);
        st.new_group(true);
        let g = st.obj;
        assert_eq!((st.project.group_of(o[1]), st.project.columns.len()), (Some(g), 3));
        // Rows from the top: layer 2, the group, layer 1 inside it, layer 0, the camera.
        let row = |i: usize, t: f32| (190.0, 44.0 + (i as f32 + t) * 32.0);
        let wait = |st: &mut Studio, b: &mut Bench| for _ in 0..40 { b.frame(st, Editor::Timeline, vec![]) };
        wait(&mut st, &mut b);
        b.hold(&mut st, row(3, 0.5), row(1, 0.7), 1, false);
        assert_eq!(st.project.group_of(o[0]), Some(g), "dropped on the header, a layer goes in");
        wait(&mut st, &mut b);
        assert_eq!(st.project.members(g).len(), 2);
        // Rows are now: layer 2, group, layer 0, layer 1. Dragged above the group, layer 0 leaves it.
        b.hold(&mut st, row(2, 0.5), row(0, 0.8), 1, false);
        assert_eq!((st.project.group_of(o[0]), st.project.columns.iter().map(|c| c.obj).collect::<Vec<_>>()), (None, vec![o[1], o[0], o[2]]));
        wait(&mut st, &mut b);
        // The header moves the whole group: rows are layer 2, layer 0, group, layer 1.
        b.hold(&mut st, row(2, 0.5), row(0, 0.1), 1, false);
        assert_eq!(st.project.columns.iter().map(|c| c.obj).collect::<Vec<_>>(), [o[0], o[2], o[1]]);
        wait(&mut st, &mut b);
        b.hold(&mut st, (190.0, row(0, 0.5).1), (190.0, row(0, 0.5).1), 1, false);
        assert_eq!(st.obj, g, "a click selects the group");
        let before = st.project.clone();
        st.undo();
        st.redo();
        assert!(st.project == before);
    }
    #[test]
    fn folding_a_group_hides_its_rows_smoothly() {
        let (mut st, mut b) = (Studio::new(), Bench::new());
        st.new_group(true);
        let g = st.obj;
        for e in [Editor::Timeline, Editor::Xsheet] { for _ in 0..30 { b.frame(&mut st, e, vec![]) } }
        // The triangle comes after the three switches.
        let t = (4.0 + 6.0 + 3.0 * 26.0 + 9.0, 44.0 + 16.0);
        b.hold(&mut st, t, t, 1, false);
        assert!(!st.project.group(g).unwrap().open);
        for _ in 0..30 { b.frame(&mut st, Editor::Timeline, vec![]) }
        // Row 1 is now the camera.
        let c = (200.0, 44.0 + 32.0 + 16.0);
        b.hold(&mut st, c, c, 1, false);
        assert_eq!(st.obj, st.project.camera);
        for e in Editor::ALL { for _ in 0..3 { b.frame(&mut st, e, vec![]) } }
    }
    #[test]
    fn group_rows_show_and_move_keys() {
        let (mut st, mut b) = (Studio::new(), Bench::new());
        st.new_group(true);
        let g = st.obj;
        st.project.object_mut(g).unwrap().channels[OPACITY].set_key(5.0, 50.0);
        b.hold(&mut st, key_at(5), key_at(5), 1, false);
        assert!(st.sheet.keys.contains(&(g, 5)) && st.obj == g);
        b.hold(&mut st, key_at(5), key_at(9), 20, false);
        assert_eq!(st.project.object(g).unwrap().channels[OPACITY].keys[0].frame, 9.0);
    }
    #[test]
    fn locked_groups_cannot_be_drawn_on() {
        let (mut st, mut b) = (Studio::new(), Bench::new());
        st.new_group(true);
        let g = st.obj;
        st.project.group_mut(g).unwrap().locked = true;
        b.drag(&mut st, Editor::Viewport, (400.0, 400.0), (800.0, 450.0));
        assert!(st.project.drawing(0, 0).is_none() && st.status.contains("group"));
        st.project.group_mut(g).unwrap().locked = false;
        b.drag(&mut st, Editor::Viewport, (400.0, 400.0), (800.0, 450.0));
        assert!(inked(&st) > 500);
        st.add_layer(LevelKind::Vector);
        assert_eq!(st.project.group_of(st.obj), None, "with the group selected, a new layer goes above it");
    }
    #[test]
    fn editors_dock_float_and_close_like_any_panel() {
        use crate::{areas::Side, prefs::{Place, Zone}};
        let mut d = Desk::arranged();
        d.settle();
        assert!(d.plan().play.width() == 0.0, "the timeline carries the playback controls");
        // Dragged by its title onto the canvas, the timeline floats, and playback gets its own bar.
        let (a, c) = (title(&d, Side::Timeline), d.plan().free.center());
        d.drag(a, c);
        assert_eq!(d.st.prefs.place(Side::Timeline), Place::Float);
        d.settle();
        assert!(d.plan().play.width() > 0.0 && d.plan().bottom.width() == 0.0);
        // Back to the bottom through the drop target over the playback bar.
        let r = d.st.prefs.cur().floating[0].rect;
        let grab = egui::pos2(r[0] + 200.0, r[1] + 14.0);
        let to = d.plan().play.center();
        d.drag(grab, to);
        assert_eq!(d.st.prefs.place(Side::Timeline), Place::Bottom);
        d.settle();
        // A second editor next to it, then their edge is dragged.
        d.st.prefs.dock(Side::Xsheet, Zone::Bottom, None);
        d.settle();
        let (a, b) = (d.card(Side::Timeline), d.card(Side::Xsheet));
        assert!(a.max.x < b.min.x && a.height() == b.height());
        let e = egui::pos2(a.max.x - 3.0, a.center().y);
        d.drag(e, e + egui::vec2(120.0, 0.0));
        d.settle();
        assert!((d.card(Side::Timeline).width() - a.width() - 120.0).abs() < 14.0);
        let e = egui::pos2(a.center().x, a.min.y + 2.0);
        d.drag(e, e - egui::vec2(0.0, 40.0));
        d.settle();
        assert!((d.card(Side::Xsheet).height() - a.height() - 40.0).abs() < 8.0);
        // Order: the Xsheet before the timeline.
        let (t, to) = (title(&d, Side::Xsheet), d.card(Side::Timeline));
        d.drag(t, egui::pos2(to.min.x + 60.0, to.center().y));
        assert_eq!(d.st.prefs.docked(Zone::Bottom), [Side::Xsheet, Side::Timeline]);
        // Into a side stack, above a panel.
        let (t, to) = (title(&d, Side::Timeline), title(&d, Side::Properties));
        d.drag(t, to - egui::vec2(0.0, 8.0));
        assert_eq!(d.st.prefs.list(true), [Side::Scene, Side::Timeline, Side::Properties]);
        for s in [Side::Xsheet, Side::Timeline] {
            d.settle();
            let r = d.card(s);
            let x = egui::pos2(r.max.x - 13.0, r.min.y + 16.0);
            d.drag(x, x);
            assert_eq!(d.st.prefs.place(s), Place::Closed, "{s:?}");
        }
        d.settle();
        assert!(d.plan().play.width() > 0.0 && d.st.prefs.pages[2].dock == [Side::Timeline, Side::Graph], "other pages are untouched");
        assert!(d.st.project.drawing(0, 0).is_none());
    }
    #[test]
    fn editors_survive_every_place_and_size() {
        use crate::{areas::Side, prefs::Zone};
        let mut d = Desk::new();
        d.st.project = demo().project;
        d.st.new_group(true);
        for s in [Side::Timeline, Side::Xsheet, Side::Graph] {
            for z in [Zone::Left, Zone::Right, Zone::Bottom] {
                d.st.prefs.dock(s, z, None);
                for (w, h) in [(1400.0, 900.0), (1040.0, 660.0), (500.0, 300.0)] {
                    for _ in 0..3 { let Desk { st, ws, b, .. } = &mut d; let _ = b.ctx.run(window(w, h, vec![]), |ctx| ws.show(ctx, st, &mut |_, _| {})); }
                }
            }
            d.st.prefs.float(s, 300.0, 200.0);
            d.settle();
        }
    }

    #[test]
    fn hold_b_sizes_horizontally_and_matches_tool_properties() {
        let mut d = Desk::new();
        let c = d.plan().free.center();
        let key = |k: Key, pressed| egui::Event::Key { key: k, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        d.run(vec![egui::Event::PointerMoved(c)]);
        d.run(vec![key(Key::B, true)]);
        d.wait();
        let start = canvas::tool_size(&d.st);
        let px = d.st.view.px;
        // Up and down change nothing; right grows, left shrinks, all the way down to 1 px.
        for y in [40.0, -60.0] { d.run(vec![egui::Event::PointerMoved(c + egui::vec2(0.0, y))]) }
        assert_eq!(canvas::tool_size(&d.st), start);
        d.run(vec![egui::Event::PointerMoved(c + egui::vec2(30.0, 50.0))]);
        assert!((canvas::tool_size(&d.st) - held_size(start, 30.0, px, &[])).abs() < 0.01);
        d.run(vec![egui::Event::PointerMoved(c + egui::vec2(-2000.0, 0.0))]);
        assert_eq!(canvas::tool_size(&d.st), 1.0, "the smallest size is reachable");
        d.run(vec![egui::Event::PointerMoved(c + egui::vec2(-1960.0, 0.0))]);
        let live = canvas::tool_size(&d.st);
        assert!((live - held_size(1.0, 40.0, px, &[])).abs() < 0.01 && live > 1.0, "turning back answers at once");
        d.run(vec![key(Key::B, false)]);
        // Tool Properties shows the very same value: the preset of the brush in hand.
        assert_eq!(d.st.brushes[d.st.brush_index()].size, live);
        assert_eq!(d.st.active_brush().size, live);
    }
    #[test]
    fn b_tapped_or_drawn_with_never_sizes() {
        let mut d = Desk::new();
        let c = d.plan().free.center();
        let key = |pressed| egui::Event::Key { key: Key::B, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        let to = |x: f32| egui::Event::PointerMoved(c + egui::vec2(x, 0.0));
        d.run(vec![to(0.0)]);
        let size = canvas::tool_size(&d.st);
        // A tap on the move.
        d.run(vec![key(true)]);
        for i in 1..=5 { d.run(vec![to(10.0 * i as f32)]) }
        assert_eq!(canvas::tool_size(&d.st), size);
        // Held on: from here only, without a jump.
        d.wait();
        assert_eq!(canvas::tool_size(&d.st), size);
        d.run(vec![to(70.0)]);
        assert!((canvas::tool_size(&d.st) - held_size(size, 20.0, d.st.view.px, &[])).abs() < 0.01);
        let set = canvas::tool_size(&d.st);
        // Let go: the size stays, whatever moves after.
        d.run(vec![key(false)]);
        assert!(d.st.sizing.is_none());
        d.run(vec![to(160.0)]);
        assert_eq!(canvas::tool_size(&d.st), set);
        // Drawing with the key still down keeps the size.
        d.run(vec![key(true)]);
        d.press(c + egui::vec2(160.0, 0.0), egui::PointerButton::Primary, true);
        d.wait();
        for i in 0..8 { d.run(vec![to(160.0 - 10.0 * i as f32)]) }
        assert_eq!(canvas::tool_size(&d.st), set);
        assert!(d.st.sizing.is_none());
    }
    /// The size after a drag of `dx` points with B held, without marks.
    fn held_size(from: f32, dx: f32, px: f32, marks: &[f32]) -> f32 {
        crate::tools::SizeDrag::new(from).step(dx, 0.016, |v| crate::shortcuts::held_speed(v, px), marks).max(1.0)
    }
    #[test]
    fn marks_hold_slow_and_quick_drags_and_skip_nothing() {
        // Frame after frame, `dx` points each.
        let run = |from: f32, dx: f32, n: usize| { let mut d = crate::tools::SizeDrag::new(from); (0..n).map(|_| d.step(dx, 0.016, |v| crate::shortcuts::held_speed(v, 1.0), &[12.0, 14.0])).collect::<Vec<f32>>() };
        let on = |l: &[f32], m: f32| l.iter().filter(|v| **v == m).count();
        let slow = run(9.0, 1.0, 200);
        for m in [12.0, 14.0] { assert!((29..=33).contains(&on(&slow, m)), "{m}: {slow:?}") }
        assert!(slow.windows(2).all(|w| w[1] >= w[0] && (w[1] > 15.0 || w[1] - w[0] < 0.35)), "{slow:?}");
        // However fast, about a quarter of a second on each: 16 frames.
        for dx in [5.0, 20.0, 80.0] { let l = run(9.0, dx, 60); for m in [12.0, 14.0] { assert!((15..=18).contains(&on(&l, m)), "{dx} {m}: {l:?}") } assert!(*l.last().unwrap() > 14.0) }
        for dx in [-1.0, -20.0] { let l = run(16.0, dx, 120); assert!(on(&l, 14.0) >= 15 && on(&l, 12.0) >= 15 && *l.last().unwrap() < 12.0, "{l:?}") }
        assert!(run(12.0, 1.0, 2)[1] > 12.0, "starting on a mark, it leaves at once");
    }
    #[test]
    fn small_sizes_are_dragged_gently_and_stop_at_marks() {
        let mut d = Desk::new();
        canvas::set_tool_size(&mut d.st, 8.0);
        d.run(vec![]);
        // The field, found by a drag that changes the size, in the options bar.
        let bar = d.plan().options;
        let (l, r) = (egui::PointerButton::Primary, egui::PointerButton::Secondary);
        let at = (0..50).map(|i| egui::pos2(bar.min.x + 10.0 + i as f32 * 10.0, bar.center().y)).find(|q| {
            d.drag(*q, *q + egui::vec2(40.0, 0.0));
            let hit = canvas::tool_size(&d.st) != 8.0;
            canvas::set_tool_size(&mut d.st, 8.0);
            hit
        }).expect("the size field") + egui::vec2(12.0, 0.0);
        let go = |d: &mut Desk, from: f32, dx: f32| { canvas::set_tool_size(&mut d.st, from); d.drag(at, at + egui::vec2(dx, 0.0)); canvas::tool_size(&d.st) };
        // About ten points for a pixel, and still the largest sizes in one drag.
        let small = go(&mut d, 8.0, 60.0);
        assert!((12.0..=14.5).contains(&small), "{small}");
        assert!(go(&mut d, 100.0, 60.0) > 170.0);
        // A right click, even one that slides, marks the size and changes nothing else.
        let right = |d: &mut Desk| {
            d.run(vec![egui::Event::PointerMoved(at)]);
            d.press(at, r, true);
            d.run(vec![egui::Event::PointerMoved(at + egui::vec2(15.0, 0.0))]);
            d.press(at + egui::vec2(15.0, 0.0), r, false);
            d.run(vec![]);
        };
        canvas::set_tool_size(&mut d.st, 12.0);
        right(&mut d);
        assert_eq!((canvas::tool_size(&d.st), d.st.prefs.size_marks.clone()), (12.0, vec![12.0]));
        // A drag stops there, and goes past it.
        canvas::set_tool_size(&mut d.st, 9.0);
        d.run(vec![egui::Event::PointerMoved(at)]);
        d.press(at, l, true);
        let mut seen = vec![];
        for i in 1..=80 { d.run(vec![egui::Event::PointerMoved(at + egui::vec2(i as f32, 0.0))]); seen.push(canvas::tool_size(&d.st)) }
        d.press(at + egui::vec2(80.0, 0.0), l, false);
        assert!(seen.iter().filter(|v| **v == 12.0).count() >= 25, "{seen:?}");
        assert!(seen.iter().any(|v| (12.05..12.35).contains(v)) && seen.iter().any(|v| (11.65..11.95).contains(v)), "nothing is skipped beside it: {seen:?}");
        assert!(*seen.last().unwrap() > 12.0 && seen.windows(2).all(|w| w[1] >= w[0]), "{seen:?}");
        // The same again takes the mark away.
        canvas::set_tool_size(&mut d.st, 12.0);
        right(&mut d);
        assert!(d.st.prefs.size_marks.is_empty());
    }
    #[test]
    fn each_tool_keeps_its_own_settings() {
        // Vector: the brush, the eraser and the paint brush each have their own size and hardness.
        let (mut st, _) = view(LevelKind::Vector, Tool::Brush);
        st.opt.size = 3.0;
        st.set_tool(Tool::Eraser);
        canvas::set_tool_size(&mut st, 44.0);
        st.set_tool(Tool::Fill);
        st.opt.tolerance = 12;
        st.set_tool(Tool::Brush);
        assert_eq!(st.opt.size, 3.0, "the brush's size came back");
        st.set_tool(Tool::Eraser);
        assert_eq!(canvas::tool_size(&st), 44.0, "and the eraser's");
        assert_eq!(st.opt.tolerance, 12, "the bucket's settings are its own too");
        // Set directly (a panel, a test): settled on the next frame all the same.
        st.tool = Tool::Brush;
        st.settle_tool();
        assert_eq!(st.opt.size, 3.0);
        // Raster: the eraser has its own size and strength; the brush keeps its preset.
        let (mut st, mut b) = view(LevelKind::Raster, Tool::Brush);
        let s = smooth(&st);
        st.pick_brush(s);
        canvas::set_tool_size(&mut st, 12.0);
        st.set_tool(Tool::Eraser);
        canvas::set_tool_size(&mut st, 70.0);
        st.eraser.opacity = 0.5;
        assert_eq!((st.active_brush().size, st.active_brush().opacity), (70.0, 0.5));
        st.set_tool(Tool::Brush);
        assert_eq!((canvas::tool_size(&st), st.brushes[s].size), (12.0, 12.0));
        b.go(&mut st, (-100.0, 0.0), (100.0, 0.0));
        assert!(inked(&st) > 0);
    }
    #[test]
    fn holding_ctrl_with_the_brush_erases_until_ctrl_is_let_go() {
        let mut d = Desk::new();
        d.settle();
        d.st.set_tool(Tool::Brush);
        let size = canvas::tool_size(&d.st);
        // Ctrl as Windows reports it: ctrl and command together.
        let win = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        let ctrl = |pressed| egui::Event::Key { key: Key::Z, physical_key: None, pressed, repeat: false, modifiers: win };
        let held = |d: &mut Desk, on: bool| d.run_with(vec![], if on { win } else { Modifiers::NONE });
        held(&mut d, true);
        assert_eq!(d.st.tool, Tool::Eraser, "Ctrl held: the eraser");
        assert!(d.st.ctrl_erase);
        held(&mut d, false);
        assert_eq!(d.st.tool, Tool::Brush, "Ctrl let go: the brush again");
        assert_eq!(canvas::tool_size(&d.st), size, "with its own settings");
        // Ctrl + Z still undoes, and the brush is back after it.
        held(&mut d, true);
        let b = canvas::tool_size(&d.st);
        d.st.set_tool(Tool::Brush);
        canvas::set_tool_size(&mut d.st, b + 5.0);
        let undo = d.st.undo.len();
        held(&mut d, true);
        d.run_with(vec![ctrl(true)], win);
        d.run_with(vec![ctrl(false)], win);
        held(&mut d, false);
        assert_eq!(d.st.tool, Tool::Brush);
        assert!(d.st.undo.len() <= undo, "Ctrl + Z still reached undo");
        // Other tools are left alone.
        d.st.set_tool(Tool::Fill);
        held(&mut d, true);
        assert_eq!(d.st.tool, Tool::Fill);
        held(&mut d, false);
    }
    #[test]
    fn the_brush_and_the_eraser_each_have_their_brush() {
        let mut d = Desk::new();
        let (a, b) = (d.st.brushes.iter().position(|b| b.name == "HB Pencil").unwrap(), d.st.brushes.iter().position(|b| b.name == "Willow Charcoal").unwrap());
        d.st.set_tool(Tool::Brush);
        d.st.pick_brush(a);
        d.st.set_tool(Tool::Eraser);
        d.st.pick_brush(b);
        assert_eq!((d.st.brush_index(), d.st.active_brush().name.as_str(), d.st.brush_name().as_str()), (b, "Willow Charcoal", "HB Pencil"));
        d.st.set_tool(Tool::Brush);
        assert_eq!(d.st.brush_index(), a, "the brush kept its own");
        // Ctrl held: the eraser's brush erases, and the interface goes on showing the brush.
        let size = canvas::tool_size(&d.st);
        let win = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        for _ in 0..3 { d.run_with(vec![], win) }
        assert_eq!((d.st.tool, d.st.shown_tool(), d.st.brush_index()), (Tool::Eraser, Tool::Brush, b));
        let erasing = canvas::tool_size(&d.st);
        assert_eq!(d.st.as_shown(|st| (st.tool, st.brush_index(), canvas::tool_size(st))), (Tool::Brush, a, size));
        assert_eq!((d.st.tool, d.st.brush_index(), canvas::tool_size(&d.st)), (Tool::Eraser, b, erasing));
        // A brush chosen in the panel meanwhile is one to paint with.
        d.st.as_shown(|st| st.pick_brush(0));
        assert_eq!(d.st.brush_index(), b);
        d.run_with(vec![], Modifiers::NONE);
        assert_eq!((d.st.tool, d.st.brush_index()), (Tool::Brush, 0));
        // The eraser's is found again in the next session, and follows its brush in the list.
        let mut st = Studio::new();
        st.prefs = serde_json::from_str(&serde_json::to_string(&d.st.prefs).unwrap()).unwrap();
        st.restore_eraser();
        st.remove_brush(0);
        st.tool = Tool::Eraser;
        assert_eq!(st.active_brush().name, "Willow Charcoal");
    }
    #[test]
    fn pen_pressure_holds_and_speed_never_stands_in_for_it() {
        // Thickness of a pressure-sized stroke, column by column.
        let stroke = |simulate: bool, frames: &dyn Fn(usize, egui::Pos2) -> Vec<egui::Event>| {
            let (mut st, mut b) = view(LevelKind::Raster, Tool::Brush);
            let s = smooth(&st);
            st.pick_brush(s);
            (st.brushes[s].size, st.brushes[s].p_size, st.simulate_pressure, st.opt.pressure) = (40.0, 1.0, simulate, true);
            let t = Editor::Viewport;
            let p = |i: usize| { let q = at(-300.0 + 20.0 * i as f32, 0.0); egui::pos2(q.0, q.1) };
            b.frame(&mut st, t, vec![egui::Event::PointerMoved(p(0))]);
            b.frame(&mut st, t, vec![egui::Event::PointerButton { pos: p(0), button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
            for i in 1..=30 { b.frame(&mut st, t, frames(i, p(i))) }
            b.frame(&mut st, t, vec![egui::Event::PointerButton { pos: p(30), button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
            b.frame(&mut st, t, vec![]);
            let Some(Drawing::Raster(r)) = st.project.drawing(0, 0) else { panic!() };
            let thick = |x: u32| (0..r.h).filter(|y| r.px[((y * r.w + x) * 4 + 3) as usize] > 128).count();
            (thick(250), thick(500))
        };
        let pen = |i: usize, q: egui::Pos2| -> Vec<egui::Event> {
            let touch = egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase: egui::TouchPhase::Move, pos: q, force: Some(0.3) };
            // The pen sends its pressure for the first frames; later frames bring only moves.
            if i < 10 { vec![egui::Event::PointerMoved(q), touch] } else { vec![egui::Event::PointerMoved(q)] }
        };
        for simulate in [false, true] {
            let (early, late) = stroke(simulate, &pen);
            assert!(early > 0 && early < 25, "light pen pressure: thin ({early})");
            assert!((late as i32 - early as i32).abs() <= 2, "frames without a force keep the pen's ({early} then {late}), simulate {simulate}");
        }
        // A mouse paints at full pressure, whatever its speed.
        let mouse = |_: usize, q: egui::Pos2| vec![egui::Event::PointerMoved(q)];
        let (a, b) = stroke(false, &mouse);
        assert!(a >= 36 && b >= 36, "full size with a mouse: {a} {b}");
    }
    /// Thickness (early, late) of a horizontal stroke: painted, or with the eraser, cleared from a
    /// full layer. `frame` gives each frame's events and may set what the tablet sent.
    fn pen_stroke(tool: Tool, setup: &dyn Fn(&mut Studio), frame: &dyn Fn(usize, egui::Pos2, &mut Studio) -> Vec<egui::Event>) -> (usize, usize) {
        let (mut st, mut b) = view(LevelKind::Raster, Tool::Brush);
        let s = smooth(&st);
        st.pick_brush(s);
        (st.brushes[s].size, st.brushes[s].p_size) = (40.0, 1.0);
        if tool == Tool::Eraser {
            if let Some(r) = st.project.ensure_drawing(0, 0, false).and_then(|d| d.edit_raster()) { r.px.edit().fill(255) }
            st.set_tool(Tool::Eraser);
            st.eraser.size = 40.0;
        }
        st.opt.pressure = true;
        setup(&mut st);
        let t = Editor::Viewport;
        let p = |i: usize| { let q = at(-300.0 + 20.0 * i as f32, 0.0); egui::pos2(q.0, q.1) };
        b.frame(&mut st, t, vec![egui::Event::PointerMoved(p(0))]);
        b.frame(&mut st, t, vec![egui::Event::PointerButton { pos: p(0), button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        for i in 1..=30 { let e = frame(i, p(i), &mut st); b.frame(&mut st, t, e) }
        st.view.wintab.clear();
        b.frame(&mut st, t, vec![egui::Event::PointerButton { pos: p(30), button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
        b.frame(&mut st, t, vec![]);
        let Some(Drawing::Raster(r)) = st.project.drawing(0, 0) else { panic!() };
        let erase = tool == Tool::Eraser;
        let thick = |x: u32| (0..r.h).filter(|y| (r.px[((y * r.w + x) * 4 + 3) as usize] > 128) != erase).count();
        (thick(250), thick(500))
    }
    fn ink(force: f32) -> impl Fn(usize, egui::Pos2, &mut Studio) -> Vec<egui::Event> {
        move |_, q, _| vec![egui::Event::PointerMoved(q), egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase: egui::TouchPhase::Move, pos: q, force: Some(force) }]
    }
    #[test]
    fn the_eraser_answers_pen_pressure() {
        for own in [true, false] {
            let setup = move |st: &mut Studio| { let i = st.brush_index(); st.brushes[i].erase_own = own; st.brushes[i].p_size = 0.0 };
            let (light, _) = pen_stroke(Tool::Eraser, &setup, &ink(0.2));
            let (full, _) = pen_stroke(Tool::Eraser, &setup, &ink(1.0));
            assert!(light > 0 && full >= 36 && light * 3 < full * 2, "a light touch erases a narrower path: {light} vs {full} (preset stamp {own})");
        }
        // Pressure off for the eraser: the full size whatever the pen does.
        let (off, _) = pen_stroke(Tool::Eraser, &|st| st.opt.pressure = false, &ink(0.2));
        assert!(off >= 36, "{off}");
    }
    #[test]
    fn a_leaning_pen_paints_wider_and_a_mouse_never_does() {
        let set = |st: &mut Studio| { let i = st.brush_index(); (st.brushes[i].p_size, st.brushes[i].tilt_size, st.brushes[i].size) = (0.0, 0.5, 20.0) };
        let lean = |t: Option<[f32; 2]>| move |i: usize, q: egui::Pos2, st: &mut Studio| { st.view.tilt = t; ink(0.8)(i, q, st) };
        let (up, _) = pen_stroke(Tool::Brush, &set, &lean(Some([0.0, 0.0])));
        let (half, _) = pen_stroke(Tool::Brush, &set, &lean(Some([0.0, 30.0])));
        let (full, _) = pen_stroke(Tool::Brush, &set, &lean(Some([-60.0, 0.0])));
        assert!((18..=22).contains(&up) && (27..=33).contains(&half) && (37..=43).contains(&full), "{up} {half} {full}");
        assert_eq!(pen_stroke(Tool::Brush, &set, &lean(None)).0, up, "a pen without tilt");
        let mouse = |_: usize, q: egui::Pos2, st: &mut Studio| { st.view.tilt = Some([60.0, 0.0]); vec![egui::Event::PointerMoved(q)] };
        assert_eq!(pen_stroke(Tool::Brush, &set, &mouse).0, up, "what the pen last said does not stay for the mouse");
        // It counts from the angle asked for.
        let late = |st: &mut Studio| { set(st); let i = st.brush_index(); st.brushes[i].tilt_angle = 40.0 };
        assert_eq!(pen_stroke(Tool::Brush, &late, &lean(Some([0.0, 30.0]))).0, up);
        // A flat stamp turns to where the pen leans, and with the view.
        let flat = |st: &mut Studio| { let i = st.brush_index(); (st.brushes[i].p_size, st.brushes[i].tilt_azimuth, st.brushes[i].roundness, st.brushes[i].size) = (0.0, true, 0.2, 40.0) };
        let (across, _) = pen_stroke(Tool::Brush, &flat, &lean(Some([0.0, 40.0])));
        let (beside, _) = pen_stroke(Tool::Brush, &flat, &lean(Some([40.0, 0.0])));
        assert!(across > 34 && beside < 14, "{across} {beside}");
    }
    #[test]
    fn shapes_carry_the_brush_on_palette_levels() {
        // How many different strengths the ink of a rectangle has: a plain line has few.
        let draw = |brush: &str, k: LevelKind| {
            let (mut st, mut b) = view(k, Tool::Brush);
            let i = st.brushes.iter().position(|b| b.name == brush).unwrap();
            st.pick_brush(i);
            st.brushes[i].size = 24.0;
            st.set_tool(Tool::Geometric);
            b.go(&mut st, (-100.0, -60.0), (100.0, 60.0));
            let f = crate::render::render_frame(&st.project, 0, 1.0, true);
            let row: Vec<u8> = (250..390).map(|x| f.pixel(x, 260).unwrap().red()).collect();
            let (lo, hi) = (*row.iter().min().unwrap() as i32, *row.iter().max().unwrap() as i32);
            (hi - lo, row.iter().map(|v| *v as u32).sum::<u32>() / row.len() as u32)
        };
        let rough = crate::brush_library::defaults().into_iter().find(|b| b.grain.is_some() && b.wet <= 0.0 && b.grain_depth > 0.5).unwrap().name;
        for k in [LevelKind::Raster, LevelKind::Toonz] {
            let (spread, mean) = draw(&rough, k);
            assert!(spread > 40 && mean < 250, "{k:?}: {rough} shows its grain ({spread}, {mean})");
        }
    }
    #[test]
    fn wintab_pressure_reaches_the_brush() {
        // The pen moves the mouse; its pressure comes through Wintab, a few packets a frame.
        let tab = |i: usize, q: egui::Pos2, st: &mut Studio| { st.view.wintab = if i % 4 == 3 { vec![] } else { vec![0.3, 0.0, 0.3] }; vec![egui::Event::PointerMoved(q)] };
        let (early, late) = pen_stroke(Tool::Brush, &|_| {}, &tab);
        assert!(early > 0 && early < 25 && (late as i32 - early as i32).abs() <= 2, "light Wintab pressure: thin ({early}, {late})");
        let (e, _) = pen_stroke(Tool::Eraser, &|_| {}, &tab);
        assert!(e > 0 && e < 25, "the eraser too: {e}");
        // A pen hovering sends zero pressure: a mouse stroke stays at full size.
        let hover = |_: usize, q: egui::Pos2, st: &mut Studio| { st.view.wintab = vec![0.0]; vec![egui::Event::PointerMoved(q)] };
        assert!(pen_stroke(Tool::Brush, &|_| {}, &hover).0 >= 36);
        // Pressure off for the brush.
        assert!(pen_stroke(Tool::Brush, &|st| st.opt.pressure = false, &tab).0 >= 36);
        // Windows Ink comes first when both speak.
        let both = |_: usize, q: egui::Pos2, st: &mut Studio| { st.view.wintab = vec![1.0]; ink(0.3)(0, q, st) };
        assert!(pen_stroke(Tool::Brush, &|_| {}, &both).0 < 25);
    }
    #[test]
    fn frame_numbers_move_the_playhead_and_ctrl_click_pins_an_onion_skin() {
        let (mut st, mut b) = (Studio::new(), Bench::new());
        st.frame = 2;
        let num = |f: usize| (392.0 + (f as f32 + 0.5) * 16.0, 12.0);
        b.hold(&mut st, num(8), num(8), 0, false);
        assert_eq!((st.view.onion_fixed.clone(), st.frame), (vec![], 8), "a click on a number moves the playhead");
        let click = |b: &mut Bench, st: &mut Studio, f: usize, button: egui::PointerButton, m: Modifiers| {
            let q = egui::pos2(392.0 + (f as f32 + 0.5) * 16.0, 34.0);
            b.mods = m;
            b.frame(st, Editor::Timeline, vec![egui::Event::PointerMoved(q)]);
            for pressed in [true, false] { b.frame(st, Editor::Timeline, vec![egui::Event::PointerButton { pos: q, button, pressed, modifiers: m }]) }
            b.mods = Modifiers::NONE;
            for _ in 0..3 { b.frame(st, Editor::Timeline, vec![]) }
        };
        use egui::PointerButton::{Primary, Secondary};
        click(&mut b, &mut st, 3, Secondary, Modifiers::COMMAND);
        assert!(st.view.onion_fixed.is_empty(), "a right click pins nothing");
        // Its menu goes away with a click elsewhere.
        b.hold(&mut st, num(8), num(8), 0, false);
        let marks = st.view.marks.clone();
        click(&mut b, &mut st, 3, Primary, Modifiers::COMMAND);
        assert_eq!(st.view.onion_fixed, vec![3], "Ctrl + click on the onion strip pins frame 4");
        assert_eq!(st.view.marks, marks, "without switching the onion skin of that frame");
        assert!(st.view.onion && st.project.skinned(st.col));
        b.hold(&mut st, num(4), num(14), 0, false);
        assert_eq!((st.view.onion_fixed.clone(), st.frame), (vec![3], 14), "it stays wherever the playhead goes");
        click(&mut b, &mut st, 3, Primary, Modifiers::COMMAND);
        assert!(st.view.onion_fixed.is_empty(), "again to unpin");
    }
    #[test]
    fn a_new_layer_over_a_selected_group_goes_above_it_in_black() {
        let mut st = Studio::new();
        for _ in 0..3 { st.add_layer(LevelKind::Raster) }
        let objs: Vec<u32> = st.project.columns[0..2].iter().map(|c| c.obj).collect();
        let g = st.project.add_group(&objs, None);
        st.select_group(g);
        st.color = [255, 0, 0, 255];
        st.add_layer(LevelKind::Toonz);
        assert_eq!(st.project.columns[st.col].group, None, "beside the group, not in it");
        assert_eq!(st.col, st.project.top_of(g) + 1, "right above it");
        assert_eq!((st.color, st.style), (crate::model::INK, 0), "a new layer starts on black");
    }
    #[test]
    fn open_recent_has_its_icon_beside_its_name() {
        let mut st = Studio::new();
        st.prefs.recent = vec![std::env::current_exe().unwrap()];
        let b = Bench::new();
        let out = b.ctx.run(window(800.0, 600.0, vec![]), |ctx| { egui::CentralPanel::default().show(ctx, |ui| { open_recent(ui, &mut st); }); });
        let text = out.shapes.iter().find_map(|s| match &s.shape { egui::Shape::Text(t) if t.galley.text().ends_with("Open recent") => Some(t.pos.y + t.galley.size().y / 2.0), _ => None }).expect("the entry");
        let icon = out.shapes.iter().any(|s| match &s.shape {
            egui::Shape::Mesh(m) => m.texture_id != egui::TextureId::default() && { let r = m.calc_bounds(); (r.center().y - text).abs() < 4.0 && (r.width() - 17.0).abs() < 2.0 },
            _ => false,
        });
        assert!(icon, "{:?}", out.shapes.iter().map(|s| format!("{:?}", s.shape.visual_bounding_rect())).collect::<Vec<_>>());
    }
    #[test]
    fn a_click_beside_the_splash_screen_puts_it_away() {
        let mut d = Desk::new();
        d.st.setup = Some(crate::dialogs::Setup::of(&d.st.project, crate::dialogs::Purpose::Splash));
        d.settle();
        let p = d.st.project.clone();
        let q = egui::pos2(12.0, 890.0);
        d.run(vec![egui::Event::PointerMoved(q)]);
        d.press(q, egui::PointerButton::Primary, true);
        d.press(q, egui::PointerButton::Primary, false);
        d.settle();
        assert!(d.st.setup.is_none(), "closed");
        assert!(d.st.project == p, "the scene open stays as it was");
    }
    #[test]
    fn windows_move_by_their_top_only() {
        // Sideways: some are as tall as the screen allows.
        let step = egui::vec2(60.0, 0.0);
        // Held at a point of the window, given from its top left corner: how far it went.
        let go = |d: &mut Desk, id: &str, at: &dyn Fn(egui::Rect) -> egui::Pos2| {
            let rect = |d: &Desk| d.b.ctx.memory(|m| m.area_rect(egui::Id::new(id))).unwrap_or_else(|| panic!("{id} is open"));
            d.settle();
            let r = rect(d);
            let q = at(r);
            d.drag(q, q + step);
            d.settle();
            rect(d).min - r.min
        };
        let open: [(&str, f32, &dyn Fn(&mut Desk)); 6] = [
            ("Preferences", 14.0, &|d| d.st.show_prefs = true),
            ("brush settings", 14.0, &|d| d.st.brush_ui.window = Some(0)),
            ("Timeline tools", 14.0, &|d| d.st.sheet.pick_exposure = Some(egui::pos2(500.0, 700.0))),
            ("pie edit", 14.0, &|d| crate::pies::edit(&mut d.st, None)),
            ("onion window", 6.0, &|d| d.st.sheet.onion_open = Some(egui::pos2(600.0, 500.0))),
            ("export-window", 9.0, &|d| d.st.ask_export()),
        ];
        for (id, y, f) in open {
            let mut d = Desk::new();
            f(&mut d);
            let w = go(&mut d, id, &|r| r.min + egui::vec2(60.0, y));
            assert!((w - step).length() < 2.0, "{id} follows its top: {w:?}");
            // The empty margins: at the left (past the edge that resizes), and at the bottom.
            let w = go(&mut d, id, &|r| egui::pos2(r.min.x + 8.0, r.center().y));
            assert_eq!(w, egui::Vec2::ZERO, "{id}, held at its side");
            let w = go(&mut d, id, &|r| egui::pos2(r.center().x, r.max.y - 8.0));
            assert_eq!(w, egui::Vec2::ZERO, "{id}, held at its bottom");
        }
        // The dialogs too, their title included.
        let dialogs: [(&str, &dyn Fn(&mut Desk)); 2] = [
            ("setup", &|d| d.st.setup_document()),
            ("unsaved", &|d| d.st.ask = Some(Then::New)),
        ];
        for (id, f) in dialogs {
            let mut d = Desk::new();
            f(&mut d);
            d.settle();
            let off = |d: &Desk| d.b.ctx.data(|x| x.get_temp::<egui::Vec2>(egui::Id::new(("modal-moved", id)))).unwrap_or_default();
            let (h, _): (f32, u64) = d.b.ctx.data(|x| x.get_temp(egui::Id::new(("modal", id)))).unwrap();
            let a = egui::pos2(700.0, 450.0 + h / 2.0 - 8.0);
            d.drag(a, a + step);
            assert_eq!(off(&d), egui::Vec2::ZERO, "{id}, held at its bottom");
            let w: f32 = if id == "setup" { 580.0 } else { 440.0 };
            let a = egui::pos2(700.0 - w / 2.0 + 100.0, 450.0 - h / 2.0 + 30.0);
            d.drag(a, a + step);
            assert!((off(&d) - step).length() < 12.0, "{id}, held by its title: {:?}", off(&d));
        }
        // The splash screen too.
        let mut d = Desk::new();
        d.st.setup = Some(crate::dialogs::Setup::of(&d.st.project, crate::dialogs::Purpose::Splash));
        d.settle();
        let (h, _): (f32, u64) = d.b.ctx.data(|x| x.get_temp(egui::Id::new(("modal", "splash")))).unwrap();
        let a = egui::pos2(700.0, 450.0 + h / 2.0 - 8.0);
        d.drag(a, a + step);
        assert_eq!(d.b.ctx.data(|x| x.get_temp::<egui::Vec2>(egui::Id::new(("modal-moved", "splash")))).unwrap_or_default(), egui::Vec2::ZERO);
    }
    #[test]
    fn a_new_scene_takes_a_preset_either_way_up_or_a_size_of_its_own() {
        let mut d = Desk::new();
        d.st.setup = Some(crate::dialogs::Setup::of(&d.st.project, crate::dialogs::Purpose::Splash));
        d.settle();
        let find = |d: &mut Desk, t: &str| d.find(t).unwrap_or_else(|| panic!("{t} is written"));
        let click = |d: &mut Desk, q: egui::Pos2| {
            d.run(vec![egui::Event::PointerMoved(q)]);
            for down in [true, false] { d.press(q, egui::PointerButton::Primary, down) }
            d.settle();
        };
        let size = |d: &Desk| d.st.setup.as_ref().map(|s| (s.w, s.h, s.own)).unwrap();
        let q = find(&mut d, "HD");
        click(&mut d, q);
        assert_eq!(size(&d), (1280, 720, false));
        // Portrait: the button at the right end of the size, above the presets.
        let full = find(&mut d, "Full HD");
        let up = egui::pos2(full.x + 45.0, full.y - 44.0);
        click(&mut d, up);
        assert_eq!(size(&d), (720, 1280, false));
        for (t, want) in [("Scope", (804, 1920, false)), ("Square", (1080, 1080, false)), ("Cinema 2K", (1080, 2048, false))] {
            let q = find(&mut d, t);
            click(&mut d, q);
            assert_eq!(size(&d), want, "{t}, still upright");
        }
        // Custom leads to the width, ready to be typed over.
        let q = find(&mut d, "Custom");
        click(&mut d, q);
        assert_eq!(size(&d), (1080, 2048, true));
        d.run(vec![egui::Event::Text("1500".into())]);
        d.key(Key::Enter, Modifiers::NONE);
        d.settle();
        assert_eq!(size(&d), (1500, 2048, true));
        let q = find(&mut d, "Create");
        click(&mut d, q);
        assert!(d.st.setup.is_none());
        assert_eq!((d.st.project.width, d.st.project.height), (1500, 2048));
    }
    #[test]
    fn the_splash_screen_is_resized_by_its_edges() {
        let mut d = Desk::new();
        d.st.setup = Some(crate::dialogs::Setup::of(&d.st.project, crate::dialogs::Purpose::Splash));
        d.settle();
        let card = |d: &Desk| {
            let (h, _): (f32, u64) = d.b.ctx.data(|x| x.get_temp(egui::Id::new(("modal", "splash")))).unwrap();
            let off = d.b.ctx.data(|x| x.get_temp::<egui::Vec2>(egui::Id::new(("modal-moved", "splash")))).unwrap_or_default();
            egui::Rect::from_center_size(d.b.ctx.screen_rect().center() + off, egui::vec2(d.st.prefs.welcome_size.map_or(crate::dialogs::SPLASH.x, |s| s[0]), h))
        };
        let near = |a: egui::Rect, b: egui::Rect| (a.min - b.min).length() < 1.5 && (a.max - b.max).length() < 1.5;
        let first = card(&d);
        // A corner: the opposite one stays.
        d.drag(first.max, first.max + egui::vec2(150.0, 50.0));
        d.settle();
        let mut want = first;
        want.max += egui::vec2(150.0, 50.0);
        let r = card(&d);
        assert!(near(r, want), "{r:?}, not {want:?}");
        // The left edge alone.
        let q = r.left_center();
        d.drag(q, q + egui::vec2(90.0, 40.0));
        d.settle();
        want.min.x += 90.0;
        let r = card(&d);
        assert!(near(r, want), "{r:?}, not {want:?}");
        // Never past the window, nor too small to use.
        d.drag(r.max, r.max + egui::vec2(3000.0, 3000.0));
        d.settle();
        let r = card(&d);
        let screen = d.b.ctx.screen_rect();
        assert!(screen.contains_rect(r) && r.max.x > screen.max.x - 10.0 && r.max.y > screen.max.y - 14.0, "{r:?}");
        d.drag(r.max, r.min);
        d.settle();
        assert_eq!(d.st.prefs.welcome_size, Some(crate::dialogs::SPLASH_LEAST.into()));
        assert!(d.st.setup.is_some(), "still open");
        // A double click on an edge gives the first size back.
        let q = card(&d).right_center();
        for down in [true, false, true, false] { d.press(q, egui::PointerButton::Primary, down) }
        d.settle();
        assert_eq!(d.st.prefs.welcome_size, None);
        assert!((card(&d).size() - first.size()).length() < 1.5);
    }
    #[test]
    fn the_splash_screen_follows_the_pointer_all_the_way() {
        let mut d = Desk::new();
        d.st.setup = Some(crate::dialogs::Setup::of(&d.st.project, crate::dialogs::Purpose::Splash));
        d.settle();
        let (h, _): (f32, u64) = d.b.ctx.data(|x| x.get_temp(egui::Id::new(("modal", "splash")))).unwrap();
        // The empty end of the header, beside the app's name.
        let a = egui::pos2(950.0, 450.0 - h / 2.0 + 40.0);
        let off = |d: &Desk| d.b.ctx.data(|x| x.get_temp::<egui::Vec2>(egui::Id::new(("modal-moved", "splash")))).unwrap_or_default();
        d.drag(a, a + egui::vec2(-400.0, 250.0));
        assert!((off(&d) - egui::vec2(-400.0, 250.0)).length() < 12.0, "{:?}", off(&d));
        assert!(d.st.setup.is_some(), "moving it does not close it");
        // A second move starts from where it was left.
        let a = a + egui::vec2(-400.0, 250.0);
        d.drag(a, a + egui::vec2(300.0, -100.0));
        assert!((off(&d) - egui::vec2(-100.0, 150.0)).length() < 20.0, "{:?}", off(&d));
    }
    #[test]
    fn tool_properties_size_is_the_size_drawn() {
        // Toonz: the panel, Hold B / E, the cursor and the stroke all use the preset's size.
        for kind in [LevelKind::Toonz, LevelKind::Raster] {
            for tool in [Tool::Brush, Tool::Eraser] {
                let (mut st, _) = view(kind, Tool::Brush);
                st.set_tool(tool);
                crate::canvas::set_tool_size(&mut st, 33.0);
                assert_eq!((crate::canvas::tool_size(&st), st.active_brush().size), (33.0, 33.0), "{kind:?} {tool:?}");
            }
        }
        // A hard round pen draws exactly the size set.
        let (mut st, mut b) = view(LevelKind::Raster, Tool::Brush);
        let i = st.brushes.iter().position(|b| b.name == "Technical Liner").unwrap();
        st.pick_brush(i);
        crate::canvas::set_tool_size(&mut st, 40.0);
        b.go(&mut st, (-200.0, 0.0), (200.0, 0.0));
        let Some(Drawing::Raster(r)) = st.project.drawing(0, 0) else { panic!() };
        let thick = (0..r.h).filter(|y| r.px[((y * r.w + r.w / 2) * 4 + 3) as usize] > 128).count();
        assert!((39..=41).contains(&thick), "40 px set, {thick} px drawn");
    }
    #[test]
    fn scene_options_are_saved_with_the_scene() {
        let dir = std::env::temp_dir().join(format!("aninim-scene-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shot.t2rs");
        let mut st = Studio::new();
        st.add_layer(LevelKind::Vector);
        st.project.ensure_drawing(1, 20, false);
        (st.project.width, st.project.height, st.project.fps, st.project.range) = (1920, 1080, 12.0, Some((2, 15)));
        st.frame = 7;
        st.select_column(1);
        st.view.onion_fixed = vec![3];
        st.view.onion_range(1, 4);
        (st.view.grid, st.view.safe, st.view.onion_opacity, st.view.onion_exposed) = (true, true, 0.6, true);
        st.view.onion_levels = [(-2, 0.3), (1, 0.0)].into();
        st.view.tex.tints = [[1, 2, 3], [4, 5, 6]];
        (st.view.light, st.create_in_hold) = (true, true);
        st.keep_scene();
        io::save(&st.project, &path).unwrap();
        let mut back = Studio::new();
        back.load(path.clone());
        let p = &back.project;
        assert_eq!((p.width, p.height, p.fps, p.range), (1920, 1080, 12.0, Some((2, 15))));
        assert_eq!((back.frame, back.col, back.view.onion_fixed.clone()), (7, 1, vec![3]));
        assert_eq!((&back.view.marks, &back.view.onion_levels), (&st.view.marks, &st.view.onion_levels));
        assert!(back.view.grid && back.view.safe && back.view.onion_exposed && back.view.onion_opacity == 0.6);
        assert_eq!(back.view.tex.tints, [[1, 2, 3], [4, 5, 6]]);
        assert!(back.view.light && back.create_in_hold, "light table and new drawing on held frames");
        // A scene from before: the preferences' tints and the usual view.
        let mut old = Studio::new();
        old.prefs.onion_tints = [[9, 9, 9], [8, 8, 8]];
        old.create_in_hold = true;
        st.project.scene = Default::default();
        io::save(&st.project, &path).unwrap();
        old.load(path);
        assert_eq!((old.frame, old.view.tex.tints, old.view.grid, old.view.light, old.create_in_hold), (0, [[9, 9, 9], [8, 8, 8]], false, false, false), "the preferences' default");
        std::fs::remove_dir_all(dir).unwrap();
    }
    // ------------------------------------------------ out of peg

    /// Three drawings, a short line on each: 100 px left before, 100 px right after, and nothing
    /// yet on the one in hand.
    fn between(kind: LevelKind) -> (Studio, Bench) {
        let (mut st, mut b) = view(kind, Tool::Brush);
        for (f, x) in [(0, -100.0), (4, 100.0)] {
            st.frame = f;
            st.project.new_drawing(0, f);
            b.go(&mut st, (x - 20.0, 0.0), (x + 20.0, 0.0));
        }
        st.project.new_drawing(0, 2);
        st.frame = 2;
        st.view.onion_exposed = true;
        st.commit();
        st.set_tool(Tool::OutOfPeg);
        (st, b)
    }
    /// Where the middle of the line of each onion skin is shown, before and after.
    fn shown(st: &Studio) -> Vec<(f32, f32)> {
        crate::pegs::ghosts(&st.project, &st.view, 0, st.frame).iter()
            .map(|g| st.view.pegs.of(g).apply(if g.frame < 2 { -100.0 } else { 100.0 }, 0.0)).map(|p| (p.0.round(), p.1.round())).collect()
    }
    #[test]
    fn out_of_peg_moves_onion_skins_and_nothing_else() {
        for k in [LevelKind::Raster, LevelKind::Vector, LevelKind::Toonz] {
            let (mut st, mut b) = between(k);
            let before = st.project.clone();
            assert_eq!(shown(&st), [(-100.0, 0.0), (100.0, 0.0)]);
            // Pressed a little beside the line.
            b.go(&mut st, (-100.0, 5.0), (-40.0, 35.0));
            assert_eq!(shown(&st), [(-40.0, 30.0), (100.0, 0.0)], "{k:?}");
            // Taken again where it is now, and moved from there.
            b.go(&mut st, (-40.0, 30.0), (-30.0, 0.0));
            assert_eq!(shown(&st), [(-30.0, 0.0), (100.0, 0.0)]);
            assert!(st.project == before, "the drawings stay as they are");
            // Painting goes on with the shift in place.
            st.set_tool(Tool::Brush);
            b.go(&mut st, (-10.0, 0.0), (10.0, 0.0));
            assert_eq!(shown(&st)[0], (-30.0, 0.0));
            assert!(st.project != before);
            st.view.pegs.back();
            assert_eq!(shown(&st), [(-100.0, 0.0), (100.0, 0.0)]);
        }
    }
    #[test]
    fn out_of_peg_turns_scales_and_puts_back() {
        let (mut st, mut b) = between(LevelKind::Vector);
        b.go(&mut st, (-100.0, 0.0), (-100.0, 50.0));
        let l = |st: &Studio| { let g = crate::pegs::ghosts(&st.project, &st.view, 0, 2)[0]; let m = st.view.pegs.of(&g); (m.apply(-120.0, 0.0), m.apply(-80.0, 0.0)) };
        // The box is 44 px high, its knob 22 px above: a quarter turn clockwise.
        b.go(&mut st, (-100.0, 6.0), (-50.0, 50.0));
        let (p, q) = l(&st);
        assert!((p.0 - q.0).abs() < 1.5 && (q.1 - p.1 - 40.0).abs() < 1.5, "upright: {p:?} {q:?}");
        assert!(((p.1 + q.1) / 2.0 - 50.0).abs() < 1.5, "about its middle");
        // Twice as far from the opposite corner: twice as large.
        b.go(&mut st, (-122.0, 76.0), (-166.0, 128.0));
        let (p, q) = l(&st);
        assert!((q.1 - p.1 - 80.0).abs() < 6.0, "{p:?} {q:?}");
        // Escape gives up a move; a double click puts the drawing back.
        let was = st.view.pegs.shifts.clone();
        b.hold_in(&mut st, Editor::Viewport, at(-122.0, 76.0), at(0.0, 0.0), 0, true);
        assert_eq!(st.view.pegs.shifts, was);
        for _ in 0..40 { b.frame(&mut st, Editor::Viewport, vec![]) }
        for _ in 0..2 { b.hold_in(&mut st, Editor::Viewport, at(-122.0, 76.0), at(-122.0, 76.0), 0, false) }
        assert!(st.view.pegs.shifts.is_empty());
    }
    #[test]
    fn out_of_peg_moves_one_side_or_layer_as_chosen() {
        use crate::pegs::Spread;
        for (spread, moved) in [(Spread::One, 1), (Spread::Side, 2), (Spread::All, 3)] {
            for layers in [false, true] {
                let (mut st, mut b) = view(LevelKind::Vector, Tool::Brush);
                st.add_layer(LevelKind::Vector);
                for c in 0..2 {
                    st.select_column(c);
                    for f in [0, 1, 3] { st.frame = f; st.project.new_drawing(c, f); b.go(&mut st, (-20.0, f as f32 * 40.0), (20.0, f as f32 * 40.0)) }
                    st.project.new_drawing(c, 2);
                }
                st.frame = 2;
                st.view.onion_exposed = true;
                (st.prefs.peg.spread, st.prefs.peg.layers) = (spread, layers);
                st.set_tool(Tool::OutOfPeg);
                b.go(&mut st, (0.0, 0.0), (50.0, 0.0));
                assert_eq!(st.view.pegs.shifts.len(), moved * if layers { 2 } else { 1 }, "{spread:?} {layers}");
                assert!(layers || st.view.pegs.shifts.iter().all(|s| s.obj == st.project.columns[1].obj), "the layer in hand");
            }
        }
    }
    #[test]
    fn out_of_peg_aligns_two_drawings_by_a_point() {
        use crate::pegs::{start_align, Meet};
        let (mut st, mut b) = between(LevelKind::Vector);
        start_align(&mut st);
        let click = |st: &mut Studio, b: &mut Bench, x: f32, y: f32| b.go(st, (x, y), (x, y));
        // The one after first: either order works.
        click(&mut st, &mut b, 100.0, 0.0);
        assert!(st.view.pegs.shifts.is_empty() && st.view.pegs.align);
        click(&mut st, &mut b, -100.0, 0.0);
        assert_eq!(shown(&st), [(0.0, 0.0), (0.0, 0.0)], "in the middle");
        assert!(!st.view.pegs.align, "then the tool moves again");
        st.view.pegs.back();
        st.prefs.peg.meet = Meet::Click;
        start_align(&mut st);
        for (x, y) in [(-100.0, 0.0), (100.0, 0.0), (0.0, -60.0)] { click(&mut st, &mut b, x, y) }
        assert_eq!(shown(&st), [(0.0, -60.0), (0.0, -60.0)], "on an arc");
    }
    #[test]
    fn out_of_peg_follows_the_playhead_as_chosen() {
        use crate::pegs::By;
        for (by, there, back) in [(By::Drawing, 0.0, 30.0), (By::Place, 30.0, 30.0), (By::Frame, 0.0, 0.0)] {
            let (mut st, mut b) = between(LevelKind::Vector);
            st.prefs.peg.by = by;
            b.go(&mut st, (-100.0, 0.0), (-70.0, 0.0));
            let first = |st: &Studio| { let l = crate::pegs::ghosts(&st.project, &st.view, 0, st.frame); st.view.pegs.of(&l[0]).0[4] };
            assert_eq!(first(&st).round(), 30.0);
            // From frame 5 the nearest drawing before is the one of frame 3, never moved itself.
            st.frame = 4;
            b.frame(&mut st, Editor::Viewport, vec![]);
            assert_eq!(first(&st).round(), there, "{by:?}");
            st.frame = 2;
            b.frame(&mut st, Editor::Viewport, vec![]);
            assert_eq!(first(&st).round(), back, "{by:?}");
        }
    }
    #[test]
    fn out_of_peg_is_saved_only_when_asked() {
        let dir = std::env::temp_dir().join(format!("aninim-pegs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shot.anm");
        for (saved, by) in [(false, crate::pegs::By::Drawing), (true, crate::pegs::By::Drawing), (true, crate::pegs::By::Frame)] {
            let (mut st, mut b) = between(LevelKind::Vector);
            (st.prefs.peg.saved, st.prefs.peg.by) = (saved, by);
            b.go(&mut st, (-100.0, 0.0), (-70.0, 0.0));
            st.keep_scene();
            io::save(&st.project, &path).unwrap();
            let mut back = Studio::new();
            back.prefs.peg = st.prefs.peg.clone();
            back.load(path.clone());
            Bench::new().frame(&mut back, Editor::Viewport, vec![]);
            assert_eq!(back.view.pegs.shifts, if saved { st.view.pegs.shifts.clone() } else { vec![] });
            // Another scene never takes them.
            back.create(&crate::dialogs::Setup::of(&back.project, crate::dialogs::Purpose::New));
            assert!(back.view.pegs.shifts.is_empty());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn out_of_peg_commands_and_reminder() {
        use crate::shortcuts::{perform, Action};
        let mut d = Desk::new();
        for f in 0..3 { d.st.project.new_drawing(0, f); }
        d.st.frame = 1;
        d.run(vec![]);
        let g = crate::pegs::ghosts(&d.st.project, &d.st.view, 0, 1)[0];
        d.st.view.pegs.shifts = vec![crate::pegs::Shift { obj: g.obj, key: g.place, m: [1.0, 0.0, 0.0, 1.0, 9.0, 0.0] }];
        for _ in 0..3 { d.run(vec![]) }
        let area = |d: &Desk| d.b.ctx.memory(|m| m.area_rect(egui::Id::new("out of peg")));
        assert!(area(&d).is_some(), "a reminder on the canvas");
        perform(Action::PegsShow, &mut d.st, &mut d.ws);
        assert_eq!(d.st.view.pegs.of(&g).0[4], 0.0);
        perform(Action::PegsShow, &mut d.st, &mut d.ws);
        assert_eq!(d.st.view.pegs.of(&g).0[4], 9.0);
        perform(Action::PegsBack, &mut d.st, &mut d.ws);
        assert!(d.st.view.pegs.shifts.is_empty());
        perform(Action::PegsAlign, &mut d.st, &mut d.ws);
        assert!(d.st.tool == Tool::OutOfPeg && d.st.view.pegs.align);
        // Without a drawing on each side there is nothing to align, and nothing breaks.
        d.st.frame = 0;
        let c = d.plan().free.center();
        d.drag(c, c);
        assert!(d.st.view.pegs.shifts.is_empty());
        for id in ["ToolOutOfPeg", "PegsBack", "PegsAlign", "PegsShow"] { assert!(crate::shortcuts::all().iter().any(|x| x.id == id), "{id} can go in a pie") }
    }
    #[test]
    fn new_documents_take_the_default_onion_colors() {
        let mut st = Studio::new();
        (st.prefs.onion_tints, st.prefs.create_in_hold) = ([[10, 20, 30], [40, 50, 60]], true);
        st.create(&crate::dialogs::Setup::of(&st.project, crate::dialogs::Purpose::New));
        assert_eq!((st.view.tex.tints, st.create_in_hold), ([[10, 20, 30], [40, 50, 60]], true));
        // A new scene drawn on a held frame gets its own drawing.
        st.project.ensure_drawing(0, 0, false);
        st.project.columns[0].add_loop(0, 4);
        let held = st.project.columns[0].cell(2);
        assert!(held.is_some() && st.project.columns[0].raw(2).is_none(), "frame 3 holds the first drawing");
        assert!(crate::canvas::target_for_test(&mut st, 2));
        assert!(st.project.columns[0].cell(2) != held, "a new drawing on the held frame");
        assert_eq!(Prefs::default().onion_tints, crate::prefs::ONION_TINTS);
    }
    #[test]
    fn fast_vector_strokes_are_curves() {
        let (worst, _) = fast_circle(LevelKind::Vector);
        // Straight pieces between the samples would stray by almost 4 px. Vector layers start with a
        // little Smooth, and drop points of less than a pixel.
        assert!(worst < 2.0, "a quick circle stays round: strays {worst} px");
        for k in [LevelKind::Raster, LevelKind::Toonz] { assert!(fast_circle(k).0 < 1.5) }
    }
    #[test]
    fn holding_b_or_e_and_moving_sizes_the_brush() {
        let mut d = Desk::new();
        let c = d.plan().free.center();
        let key = |k: Key, pressed| egui::Event::Key { key: k, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        for (k, tool) in [(Key::B, Tool::Brush), (Key::E, Tool::Eraser)] {
            d.run(vec![egui::Event::PointerMoved(c)]);
            d.run(vec![key(k, true)]);
            d.wait();
            assert_eq!(d.st.tool, tool);
            // Each tool's own size, read once it is in hand.
            let before = canvas::tool_size(&d.st);
            for i in 1..=8 { d.run(vec![egui::Event::PointerMoved(c + egui::vec2(6.0 * i as f32, 0.0))]) }
            assert!(d.st.sizing.as_ref().is_some_and(|z| z.moved));
            d.run(vec![key(k, false)]);
            d.run(vec![]);
            let after = canvas::tool_size(&d.st);
            assert!(d.st.sizing.is_none() && (after - held_size(before, 48.0, d.st.view.px, &[])).abs() < 0.01 && after > before, "{k:?}: {before} → {after}");
            assert!(d.st.project.drawing(0, 0).is_none(), "nothing was drawn");
        }
        // A plain tap only switches tools: the brush's own size is what it was.
        d.key(Key::B, Modifiers::NONE);
        let size = canvas::tool_size(&d.st);
        d.key(Key::E, Modifiers::NONE);
        d.key(Key::B, Modifiers::NONE);
        assert!(d.st.tool == Tool::Brush && canvas::tool_size(&d.st) == size);
    }
    #[test]
    fn the_eraser_erases_with_the_brush_stamp() {
        assert!(!crate::brush_library::defaults().iter().any(|b| b.blend == crate::brush_engine::Blend::Erase), "no eraser-only presets");
        let (mut st, mut b) = view(LevelKind::Raster, Tool::Brush);
        let i = st.brushes.iter().position(|b| b.name == "Willow Charcoal").unwrap();
        st.pick_brush(i);
        b.go(&mut st, (-100.0, 0.0), (100.0, 0.0));
        st.tool = Tool::Eraser;
        st.pick_brush(i);
        assert!(st.active_brush().tip.is_some() && st.active_brush().blend == crate::brush_engine::Blend::Erase && st.brush_index() == i);
        let ink = |st: &Studio| match st.project.drawing(0, 0) { Some(Drawing::Raster(r)) => r.px.full().chunks(4).map(|p| p[3] as usize).sum::<usize>(), _ => 0 };
        let before = ink(&st);
        b.go(&mut st, (-100.0, 0.0), (100.0, 0.0));
        assert!(ink(&st) * 10 < before * 7, "a textured stamp erases most of the stroke: {before} → {}", ink(&st));
    }
    #[test]
    fn right_click_menus_open_on_the_canvas_and_the_nodes() {
        let mut d = Desk::new();
        let c = d.plan().free.center();
        d.run(vec![egui::Event::PointerMoved(c)]);
        d.press(c, egui::PointerButton::Secondary, true);
        d.press(c, egui::PointerButton::Secondary, false);
        d.settle();
        assert!(d.st.view.menu.is_some());
        // "Show grid" is the eleventh line of the menu.
        let out = d.b.ctx.memory(|m| m.area_rect(egui::Id::new("canvas menu"))).unwrap();
        assert!(out.height() > 200.0);
        d.key(Key::Escape, Modifiers::NONE);
        assert!(d.st.view.menu.is_none());
        let n = d.st.project.graph.nodes.len();
        d.ws.focus(Editor::Nodes, &mut d.st);
        d.st.project.graph.add_fx(d.st.obj, crate::node_fx::Kind::Glow);
        d.st.nodes.sel = vec![d.st.project.graph.nodes.last().unwrap().id];
        d.settle();
        crate::node_editor::duplicate_selected(&mut d.st);
        assert_eq!(d.st.project.graph.nodes.len(), n + 2, "an effect is duplicated");
    }

    #[test]
    fn the_compositor_bar_is_customised_and_reordered() {
        use crate::node_editor::NodeTool;
        let mut d = Desk::new();
        d.ws.focus(Editor::Nodes, &mut d.st);
        d.settle();
        assert!(!d.st.prefs.node_tools.iter().any(|t| t.0 == NodeTool::Mute && t.1), "no Mute button by default");
        let shown = |d: &Desk| d.st.prefs.node_tools.iter().filter(|t| t.1).map(|t| t.0).collect::<Vec<_>>();
        assert_eq!(shown(&d), [NodeTool::Add, NodeTool::Preview, NodeTool::Delete, NodeTool::Frame, NodeTool::Arrange, NodeTool::Grid]);
        // Pinned at the top of the node area, level with the view switches.
        let p = d.plan();
        let bar = d.b.ctx.memory(|m| m.area_rect(egui::Id::new(("float", "nodebar")))).unwrap();
        assert!(bar.min.y == p.view.min.y && bar.min.x == p.free.min.x && bar.max.x < p.view.min.x);
        // The last button dragged onto the first one.
        let (first, last) = (egui::pos2(bar.min.x + 30.0, bar.center().y), egui::pos2(bar.max.x - 22.0, bar.center().y));
        d.drag(last, first);
        assert_eq!(shown(&d)[0], NodeTool::Arrange);
        d.run(vec![egui::Event::PointerMoved(first)]);
        d.press(first, egui::PointerButton::Secondary, true);
        d.press(first, egui::PointerButton::Secondary, false);
        d.settle();
        assert!(d.st.nodes.customizing(), "right-click opens the tool list");
        let q: Prefs = serde_json::from_str(r#"{"node_tools":[["Mute",true],["Mute",false]]}"#).unwrap();
        let q = q.sane();
        assert_eq!(q.node_tools.len(), NodeTool::ALL.len());
        assert!([NodeTool::Arrange, NodeTool::Grid].iter().all(|t| q.node_tools.contains(&(*t, true))), "the grid and the arranging come shown");
    }
    #[test]
    fn right_click_on_the_wheel_keys_the_colour() {
        let mut d = Desk::new();
        d.st.add_layer(LevelKind::Toonz);
        d.st.set_color([200, 40, 40, 255]);
        d.settle();
        let card = d.card(crate::areas::Side::Color);
        let at = egui::pos2(card.center().x, card.min.y + 32.0 + 5.0 + 70.0);
        d.run(vec![egui::Event::PointerMoved(at)]);
        d.press(at, egui::PointerButton::Secondary, true);
        d.press(at, egui::PointerButton::Secondary, false);
        d.settle();
        assert_eq!(d.st.color, [200, 40, 40, 255], "the right button chooses no colour");
        let menu = d.b.ctx.memory(|m| m.layer_ids().filter(|l| l.order == egui::Order::Foreground).find_map(|l| m.area_rect(l.id))).expect("a menu opens");
        let (row, col) = (egui::pos2(menu.min.x + 40.0, menu.min.y + 18.0), d.st.col);
        d.drag(row, row);
        assert!(d.st.project.style_keyed(col, 0, d.st.frame), "New keyframe");
        // Another frame, another colour, chosen on the wheel: a key by itself only when asked.
        d.st.commit();
        d.st.frame = 6;
        d.settle();
        d.drag(at, at + egui::vec2(-20.0, 20.0));
        d.settle();
        assert!(!d.st.project.style_keyed(col, 0, 6) && d.st.project.column_colors(col, 6)[0] != [200, 40, 40, 255]);
        d.st.prefs.auto_key = true;
        d.drag(at, at + egui::vec2(-24.0, 20.0));
        d.settle();
        assert!(d.st.project.style_keyed(col, 0, 6) && d.st.project.column_colors(col, 0)[0] == [200, 40, 40, 255]);
        // One undo takes that key back.
        d.st.commit();
        d.key(Key::Z, Modifiers::COMMAND);
        d.settle();
        assert!(!d.st.project.style_keyed(col, 0, 6) && d.st.project.style_keyed(col, 0, 0));
        // Copy and paste with the pointer on the panel: styles, not frames.
        d.run(vec![egui::Event::PointerMoved(at)]);
        d.run(vec![egui::Event::Copy]);
        d.st.add_layer(LevelKind::Vector);
        d.run(vec![egui::Event::PointerMoved(at)]);
        d.run(vec![egui::Event::Paste("#c82828".into())]);
        assert_eq!(d.st.palette().len(), 2);
        assert!(d.st.project.style_keyed(d.st.col, 1, 0));
    }
    #[test]
    fn right_click_on_a_brush_offers_settings_duplicate_and_delete() {
        let mut d = Desk::new();
        d.settle();
        let card = d.card(crate::areas::Side::Brushes);
        // First brush row, under the search field and the first category title.
        let at = egui::pos2(card.center().x, card.min.y + 32.0 + 5.0 + 34.0 + 40.0 + 30.0);
        d.run(vec![egui::Event::PointerMoved(at)]);
        d.press(at, egui::PointerButton::Secondary, true);
        d.press(at, egui::PointerButton::Secondary, false);
        d.settle();
        assert!(d.st.brush_ui.window.is_none(), "a menu, not the window");
        let menu = d.b.ctx.memory(|m| m.layer_ids().filter(|l| l.order == egui::Order::Foreground).find_map(|l| m.area_rect(l.id))).expect("a menu opens");
        assert!(menu.height() > 118.0 && menu.height() < 168.0, "a title and four lines: {menu:?}");
        // Second line: Settings.
        let row = |k: f32| egui::pos2(menu.min.x + 40.0, menu.max.y - 6.0 - (3.0 - k) * 28.0 - 14.0);
        let n = d.st.brushes.len();
        d.drag(row(2.0), row(2.0));
        assert_eq!(d.st.brushes.len(), n + 1, "Duplicate");
        let i = n;
        d.st.brush_ui.window = Some(i);
        d.settle();
        assert!(d.b.ctx.memory(|m| m.area_rect(egui::Id::new("brush settings"))).is_some_and(|r| r.height() > 200.0));
        for t in [crate::brush_panel::Tab::Shape, crate::brush_panel::Tab::Grain, crate::brush_panel::Tab::Dynamics, crate::brush_panel::Tab::Paint] { d.st.brush_ui.tab = t; d.settle() }
        let before = d.st.brushes.len();
        d.st.remove_brush(i);
        assert_eq!(d.st.brushes.len(), before - 1);
    }
    #[test]
    fn previews_show_marks_only() {
        // Every built-in brush, as an eraser, wet or with a blend mode: nothing but grey marks.
        for b in crate::brush_library::defaults() {
            for (blend, wet) in [(b.blend, b.wet), (crate::brush_engine::Blend::Erase, 0.0), (crate::brush_engine::Blend::Multiply, 0.6)] {
                let px = crate::brush_engine::preview(&crate::brush_engine::Brush { blend, wet, ..b.clone() }, 176, 44);
                assert!(px.chunks(4).all(|p| p[0] == p[1] && p[1] == p[2]), "{}: no coloured backdrop", b.name);
                assert!(px.chunks(4).filter(|p| p[3] > 40).count() > 80, "{} {blend:?} leaves a mark", b.name);
            }
            let s = crate::brush_engine::stamp_preview(&b, 64);
            assert!(s[(32 * 64 + 32) * 4 + 3] > 0 || b.tip.is_some(), "{}", b.name);
            assert_eq!(s[3], 0, "{}: corners stay empty", b.name);
        }
        let g = crate::brush_engine::grain_preview(&crate::brush_library::paper(), 32);
        assert!(g.chunks(4).all(|p| p[3] == 255) && g.chunks(4).map(|p| p[0]).collect::<std::collections::HashSet<_>>().len() > 8);
    }

    #[test]
    fn xsheet_cells_move_to_another_column() {
        let (mut st, mut b) = (Studio::new(), Bench::new());
        (st.project.width, st.project.height) = (4, 4);
        st.add_layer(LevelKind::Raster);
        st.select_column(0);
        for f in [0, 2] { st.project.new_drawing(0, f); }
        st.commit();
        let ch = (st.sheet.cell_w * 1.6).clamp(22.0, 48.0);
        let cell = |c: usize, f: usize| (64.0 + 128.0 * c as f32 + 50.0, 98.0 + 16.0 + (f as f32 + 0.5) * ch);
        let t = Editor::Xsheet;
        let hold = |st: &mut Studio, b: &mut Bench, a: (f32, f32), z: (f32, f32), wait: usize| {
            let ev = |p: (f32, f32), pressed| egui::Event::PointerButton { pos: egui::pos2(p.0, p.1), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            b.frame(st, t, vec![egui::Event::PointerMoved(egui::pos2(a.0, a.1))]);
            b.frame(st, t, vec![ev(a, true)]);
            for _ in 0..wait { b.frame(st, t, vec![]) }
            for i in 1..=6 { let k = i as f32 / 6.0; b.frame(st, t, vec![egui::Event::PointerMoved(egui::pos2(a.0 + (z.0 - a.0) * k, a.1 + (z.1 - a.1) * k))]) }
            b.frame(st, t, vec![ev(z, false)]);
            for _ in 0..3 { b.frame(st, t, vec![]) }
        };
        for _ in 0..3 { b.frame(&mut st, t, vec![]) }
        // Select frames 1 to 3 of the first column, then hold and drag them to the second one.
        hold(&mut st, &mut b, cell(0, 0), cell(0, 2), 0);
        assert_eq!(st.sheet.sel, Some(timeline::Sel { col: 0, to: 0, a: 0, b: 2 }));
        hold(&mut st, &mut b, cell(0, 1), cell(1, 2), 20);
        let (c0, c1) = (&st.project.columns[0], &st.project.columns[1]);
        assert!(c0.cells.iter().all(|c| c.is_none()), "{:?}", c0.cells);
        assert!(c1.raw(1).is_some() && c1.raw(3).is_some() && st.project.drawing(1, 1).is_some(), "{:?}", c1.cells);
        assert_eq!((st.col, st.sheet.sel.unwrap().col), (1, 1));
        st.commit();
        st.undo();
        assert!(st.project.columns[0].raw(0).is_some() && st.project.columns[1].cells.is_empty());
        // Middle button: panning.
        let at = egui::pos2(500.0, 500.0);
        let frame = st.frame;
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Middle, pressed, modifiers: Modifiers::NONE };
        b.frame(&mut st, t, vec![egui::Event::PointerMoved(at)]);
        b.frame(&mut st, t, vec![press(true)]);
        for i in 1..=6 { b.frame(&mut st, t, vec![egui::Event::PointerMoved(at - egui::vec2(0.0, 30.0 * i as f32))]) }
        b.frame(&mut st, t, vec![press(false)]);
        b.frame(&mut st, t, vec![]);
        assert_eq!(st.frame, frame, "panning never moves the playhead");
        b.hold(&mut st, (400.0, 60.0), (400.0, 60.0), 0, false);
        let before = st.frame;
        b.frame(&mut st, Editor::Timeline, vec![egui::Event::PointerMoved(egui::pos2(700.0, 120.0))]);
        b.frame(&mut st, Editor::Timeline, vec![egui::Event::PointerButton { pos: egui::pos2(700.0, 120.0), button: egui::PointerButton::Middle, pressed: true, modifiers: Modifiers::NONE }]);
        for i in 1..=6 { b.frame(&mut st, Editor::Timeline, vec![egui::Event::PointerMoved(egui::pos2(700.0 - 40.0 * i as f32, 120.0))]) }
        b.frame(&mut st, Editor::Timeline, vec![egui::Event::PointerButton { pos: egui::pos2(460.0, 120.0), button: egui::PointerButton::Middle, pressed: false, modifiers: Modifiers::NONE }]);
        assert_eq!(st.frame, before);
        assert!(st.sheet.sel.is_some_and(|s| s.a == st.frame), "the selection is untouched");
    }
    #[test]
    fn over_the_layer_list_the_clipboard_and_d_are_about_layers() {
        let mut d = Desk::new();
        for _ in 0..2 { d.st.add_layer(LevelKind::Vector) }
        (d.st.project.width, d.st.project.height) = (4, 4);
        d.st.project.new_drawing(2, 0);
        let b = d.plan().bottom;
        // Somewhere on the layer list, then on the frames.
        let spot = |d: &mut Desk, layers: bool| {
            for y in 0..(b.height() as usize / 8) { for x in 0..(b.width() as usize / 40) {
                let q = b.min + egui::vec2(20.0 + x as f32 * 40.0, b.height() - 14.0 - y as f32 * 8.0);
                d.run(vec![egui::Event::PointerMoved(q)]);
                d.run(vec![]);
                if d.st.sheet.over_layers == layers { return q }
            } }
            panic!("nowhere")
        };
        let ctrl = Modifiers { ctrl: true, command: true, ..Default::default() };
        let ctx = d.b.ctx.clone();
        let at = spot(&mut d, true);
        d.key(Key::D, Modifiers::NONE);
        assert_eq!((d.st.project.columns.len(), d.st.project.columns[2].cells.len()), (4, 1), "D");
        d.key(Key::D, ctrl);
        assert_eq!(d.st.project.columns.len(), 5, "Ctrl D");
        d.st.copy_paste(&ctx, true, false, false);
        d.st.copy_paste(&ctx, false, false, true);
        assert_eq!(d.st.project.columns.len(), 6, "Ctrl C, Ctrl V");
        d.st.copy_paste(&ctx, false, true, false);
        assert_eq!(d.st.project.columns.len(), 5, "Ctrl X");
        // On the frames, frames; what was copied last is what is pasted.
        d.run(vec![egui::Event::PointerMoved(at + egui::vec2(600.0, 0.0))]);
        d.run(vec![]);
        assert!(!d.st.sheet.over_layers);
        d.st.copy_paste(&ctx, false, false, true);
        assert_eq!(d.st.project.columns.len(), 6, "a layer is pasted from anywhere");
        d.st.select_column(2);
        d.st.frame = 0;
        d.st.sheet.sel = Some(timeline::Sel { col: 2, to: 2, a: 0, b: 0 });
        d.key(Key::D, ctrl);
        assert_eq!((d.st.project.columns.len(), d.st.project.columns[2].cells.len()), (6, 2), "Ctrl D repeats the frame");
        d.st.copy_paste(&ctx, true, false, false);
        d.st.copy_paste(&ctx, false, false, true);
        assert_eq!((d.st.project.columns.len(), d.st.project.columns[2].cells.len()), (6, 3));
    }
    const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    #[test]
    fn ctrl_r_does_the_last_command_again_and_reverse_has_moved() {
        let mut d = Desk::new();
        d.key(Key::R, CTRL);
        assert_eq!(d.st.status, "Nothing to repeat yet");
        let n = d.st.project.columns.len();
        d.key(Key::V, Modifiers::ALT);
        for _ in 0..2 { d.st.commit(); d.key(Key::R, CTRL) }
        assert_eq!(d.st.project.columns.len(), n + 3, "a new layer, twice again");
        assert_eq!(d.st.active_kind(), Some(LevelKind::Vector));
        assert_eq!(d.st.status, "Repeated: New layer");
        // What does not change the scene does not count, and undo does not either.
        d.key(Key::ArrowRight, Modifiers::NONE);
        d.st.commit();
        d.st.undo();
        assert_eq!(d.st.project.columns.len(), n + 2);
        assert_eq!(crate::repeat::name(&d.st), Some("New layer"));
        // Repeating it is an undo step like any other.
        d.key(Key::R, CTRL);
        d.st.commit();
        d.st.undo();
        assert_eq!(d.st.project.columns.len(), n + 2);
        // On another selection.
        d.st.select_column(0);
        for f in 0..6 { d.st.project.new_drawing(0, f); }
        let sel = |a, b| Some(timeline::Sel { col: 0, to: 0, a, b });
        let seq = |d: &Desk| (0..6).map(|f| d.st.project.columns[0].cell(f).unwrap()).collect::<Vec<_>>();
        d.st.sheet.sel = sel(0, 2);
        d.key(Key::R, Modifiers { shift: true, ..CTRL });
        assert_eq!(seq(&d), [3, 2, 1, 4, 5, 6], "Ctrl + Shift + R reverses");
        d.st.sheet.sel = sel(3, 5);
        d.key(Key::R, CTRL);
        assert_eq!(seq(&d), [3, 2, 1, 6, 5, 4]);
        // One's own shortcut wins over a default.
        let defs = crate::shortcuts::all();
        let grid = defs.iter().find(|d| d.name == "Grid").unwrap();
        d.st.prefs.keys = serde_json::from_str(&format!("{{\"{}\":\"Ctrl + R\"}}", grid.id)).unwrap();
        let on = d.st.view.grid;
        d.key(Key::R, CTRL);
        assert_eq!((d.st.view.grid, seq(&d)), (!on, vec![3, 2, 1, 6, 5, 4]));
    }
    #[test]
    fn ctrl_r_deletes_the_next_layer_and_repeats_on_the_layer_active_then() {
        let mut st = Studio::new();
        for _ in 0..4 { st.add_layer(LevelKind::Vector) }
        st.sheet.layer_focus = true;
        st.view.hover = false;
        timeline::delete_selection(&mut st);
        crate::repeat::again(&mut st);
        assert_eq!(st.project.columns.len(), 3);
        // Effects, on another layer.
        let glow = crate::node_fx::Kind::Glow;
        let o = st.project.columns[0].obj;
        crate::repeat::first(&mut st, "Add effect Glow", |st| { st.project.graph.add_fx(o, glow); }, move |st| { let o = st.obj; st.project.graph.add_fx(o, glow); });
        st.select_column(2);
        crate::repeat::again(&mut st);
        let count = |st: &Studio, c: usize| st.project.graph.chain(st.project.columns[c].obj).unwrap().fx.len();
        assert_eq!([0, 1, 2].map(|c| count(&st, c)), [1, 0, 1]);
        // The same parent for another layer; itself is left out.
        st.sheet.layers = [st.project.columns[0].obj, st.project.columns[1].obj].into();
        st.select_column(1);
        st.sheet.picked = vec![st.project.columns[0].obj, st.project.columns[1].obj];
        timeline::parent_key(&mut st);
        let boss = st.project.columns.iter().find(|c| st.project.objects.iter().any(|o| o.parent == Some(c.obj))).unwrap().obj;
        st.sheet.layers.clear();
        st.sheet.picked.clear();
        st.select_column(2);
        crate::repeat::again(&mut st);
        assert_eq!(st.project.object(st.obj).unwrap().parent, Some(boss), "{}", st.status);
    }
    #[test]
    fn ctrl_r_draws_the_same_stroke_on_another_drawing() {
        for kind in LevelKind::ALL {
            for tool in [Tool::Brush, Tool::Geometric, Tool::PaintBrush] {
                if !tool.works_on(Some(kind)) { continue }
                let mut d = Desk::new();
                d.st.add_layer(kind);
                d.st.set_tool(tool);
                let col = d.st.col;
                for f in [0, 5] { d.st.project.new_drawing(col, f); }
                d.st.frame = 0;
                let c = d.plan().free.center();
                d.drag(c, c + egui::vec2(120.0, 60.0));
                d.st.frame = 5;
                d.st.set_tool(Tool::Animate);
                d.run(vec![]);
                let blank = render_frame(&d.st.project, 5, 1.0, true).data().to_vec();
                d.key(Key::R, CTRL);
                let (a, b) = (render_frame(&d.st.project, 0, 1.0, true), render_frame(&d.st.project, 5, 1.0, true));
                assert!(b.data() != &blank[..], "{kind:?} {tool:?}: nothing drawn, {}", d.st.status);
                let off = a.data().iter().zip(b.data()).filter(|(a, b)| a.abs_diff(**b) > 24).count();
                assert!(off * 2000 < a.data().len(), "{kind:?} {tool:?}: {off} values differ");
                let ink = blank.iter().zip(a.data()).filter(|(a, b)| a.abs_diff(**b) > 24).count();
                assert!(off * 20 < ink.max(20), "{kind:?} {tool:?}: {off} of {ink}");
                // Not on a locked layer, nor on another type.
                let kept = d.st.project.clone();
                d.st.project.columns[col].locked = true;
                d.key(Key::R, CTRL);
                d.st.project.columns[col].locked = false;
                assert!(d.st.project == kept && d.st.status.contains("locked"));
            }
        }
    }
    #[test]
    fn ctrl_r_erases_and_fills_the_same_place() {
        for kind in LevelKind::ALL {
            let mut d = Desk::new();
            d.st.add_layer(kind);
            let col = d.st.col;
            for f in [0, 5] { d.st.project.new_drawing(col, f); }
            let c = d.plan().free.center();
            d.st.frame = 0;
            d.st.set_tool(Tool::Brush);
            d.drag(c, c + egui::vec2(120.0, 0.0));
            d.st.frame = 5;
            d.key(Key::R, CTRL);
            let whole = render_frame(&d.st.project, 5, 1.0, true).data().to_vec();
            d.st.frame = 0;
            d.st.set_tool(Tool::Eraser);
            d.drag(c + egui::vec2(50.0, -30.0), c + egui::vec2(50.0, 30.0));
            assert_eq!(crate::repeat::name(&d.st), Some("Eraser stroke"));
            d.st.frame = 5;
            d.st.set_tool(Tool::Brush);
            d.key(Key::R, CTRL);
            let (a, b) = (render_frame(&d.st.project, 0, 1.0, true), render_frame(&d.st.project, 5, 1.0, true));
            let far = |a: &[u8], b: &[u8]| a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 24).count();
            assert!(far(&whole, b.data()) > 0, "{kind:?}: nothing erased, {}", d.st.status);
            assert!(far(a.data(), b.data()) * 10 < far(&whole, b.data()).max(10), "{kind:?}: {} {}", far(a.data(), b.data()), far(&whole, b.data()));
        }
        let mut d = Desk::new();
        d.st.add_layer(LevelKind::Raster);
        let col = d.st.col;
        for f in [0, 5] { d.st.project.new_drawing(col, f); }
        d.st.frame = 0;
        d.st.set_tool(Tool::Fill);
        d.st.opt.fill = crate::tools::Region::Normal;
        let c = d.plan().free.center();
        d.drag(c, c);
        d.st.frame = 5;
        d.key(Key::R, CTRL);
        let px = |d: &Desk, f| match d.st.project.drawing(col, f) { Some(Drawing::Raster(r)) => r.at(r.w / 2, r.h / 2), _ => panic!() };
        assert!(px(&d, 0)[3] == 255 && px(&d, 5) == px(&d, 0), "{:?} {:?} {}", px(&d, 0), px(&d, 5), d.st.status);
    }
    #[test]
    fn ctrl_r_moves_a_layer_as_much_once_more() {
        let get = |st: &Studio, c: usize| st.project.object(st.obj).unwrap().channels[c].base(st.frame as f32);
        let mut d = Desk::new();
        d.st.set_tool(Tool::Animate);
        let c = d.plan().free.center();
        d.drag(c, c + egui::vec2(60.0, 24.0));
        let (x, y) = (get(&d.st, POS_X), get(&d.st, POS_Y));
        assert!(x > 1.0 && y > 1.0 && crate::repeat::name(&d.st) == Some("Move"));
        d.key(Key::R, CTRL);
        assert!((get(&d.st, POS_X) - 2.0 * x).abs() < 0.01 && (get(&d.st, POS_Y) - 2.0 * y).abs() < 0.01);
        // For another layer, from where it is.
        d.st.add_layer(LevelKind::Vector);
        let o = d.st.obj;
        d.st.project.object_mut(o).unwrap().channels[POS_X].default = 7.0;
        d.key(Key::R, CTRL);
        assert!((get(&d.st, POS_X) - 7.0 - x).abs() < 0.01);
        // G, R or S without dragging; Escape is no operation.
        let turn = |d: &mut Desk, last: Key| {
            d.run(vec![egui::Event::PointerMoved(c + egui::vec2(150.0, 0.0))]);
            d.run(vec![]);
            d.key(Key::S, Modifiers::NONE);
            d.run(vec![egui::Event::PointerMoved(c + egui::vec2(260.0, 0.0))]);
            d.key(last, Modifiers::NONE);
        };
        turn(&mut d, Key::Escape);
        assert_eq!(crate::repeat::name(&d.st), Some("Move"));
        turn(&mut d, Key::Enter);
        assert_eq!(crate::repeat::name(&d.st), Some("Scale"));
        let k = get(&d.st, SCALE_X) / 100.0;
        assert!(k > 1.05);
        d.key(Key::R, CTRL);
        assert!((get(&d.st, SCALE_X) - 100.0 * k * k).abs() < 0.1);
    }
    #[test]
    fn ctrl_r_moves_the_selected_strokes_again() {
        let mut d = Desk::new();
        d.st.add_layer(LevelKind::Vector);
        let c = d.plan().free.center();
        d.st.set_tool(Tool::Brush);
        d.drag(c, c + egui::vec2(100.0, 40.0));
        d.st.set_tool(Tool::Select);
        d.run(vec![]);
        d.st.view.selected = vec![0];
        let left = |d: &Desk| match d.st.project.drawing(d.st.col, d.st.frame) { Some(Drawing::Vector(v)) => v.strokes[0].pts[0], _ => panic!() };
        let a = left(&d);
        d.drag(c + egui::vec2(50.0, 20.0), c + egui::vec2(80.0, 20.0));
        let b = left(&d);
        assert!(b[0] - a[0] > 1.0 && crate::repeat::name(&d.st) == Some("Move the selection"), "{:?}", crate::repeat::name(&d.st));
        d.key(Key::R, CTRL);
        assert!((left(&d)[0] - b[0] - (b[0] - a[0])).abs() < 0.05);
        d.st.view.selected.clear();
        let kept = d.st.project.clone();
        d.key(Key::R, CTRL);
        assert!(d.st.project == kept && d.st.status.starts_with("Select something"));
    }
    #[test]
    fn stage_rows_are_picked_with_ctrl_and_shift_then_parented_by_key() {
        let mut d = Desk::new();
        for _ in 0..4 { d.st.add_layer(LevelKind::Vector) }
        let l: Vec<u32> = d.st.project.columns.iter().map(|c| c.obj).collect();
        let order = panels::rows(&d.st.project);
        // The panel alone on the screen: rows of 27 points from the top.
        let mut b = Bench::new();
        let mut click = |st: &mut Studio, obj: u32, m: Modifiers, slip: f32| {
            let q = egui::pos2(120.0, order.iter().position(|o| *o == obj).unwrap() as f32 * 27.0 + 9.0);
            let to = q + egui::vec2(0.0, slip);
            let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: m };
            for e in [vec![], vec![egui::Event::PointerMoved(q)], vec![button(q, true)], vec![egui::Event::PointerMoved(to)], vec![button(to, false)], vec![]] {
                b.t += 0.016;
                let i = egui::RawInput { modifiers: m, time: Some(b.t), ..window(400.0, 600.0, e) };
                let _ = b.ctx.run(i, |ctx| { egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| panels::outliner(ui, st)); });
            }
            for _ in 0..30 { b.t += 0.05; let i = egui::RawInput { time: Some(b.t), ..window(400.0, 600.0, vec![]) }; let _ = b.ctx.run(i, |ctx| { egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| panels::outliner(ui, st)); }); }
        };
        let ctrl = Modifiers { ctrl: true, command: true, ..Default::default() };
        let sorted = |st: &Studio| { let mut v = timeline::selected_objects(st); v.sort(); v };
        let st = &mut d.st;
        click(st, l[0], Modifiers::NONE, 0.0);
        click(st, l[2], ctrl, 0.0);
        click(st, l[4], ctrl, 9.0);
        assert_eq!(sorted(st), [l[0], l[2], l[4]], "one by one, even when the pen slips");
        click(st, l[2], ctrl, 0.0);
        assert_eq!(sorted(st), [l[0], l[4]], "and back out");
        click(st, l[1], Modifiers::NONE, 0.0);
        click(st, l[4], Modifiers::SHIFT, 0.0);
        assert_eq!(sorted(st), l[1..=4], "from the first to the last");
        click(st, l[3], Modifiers::SHIFT, 0.0);
        assert_eq!(sorted(st), l[1..=3], "Shift again: still from the first one");
        // The last one picked is the parent.
        let parents = |d: &Desk| l.iter().map(|o| d.st.project.object(*o).unwrap().parent).collect::<Vec<_>>();
        d.key(Key::P, ctrl);
        assert_eq!(parents(&d), [None, Some(l[3]), Some(l[3]), None, None], "{}", d.st.status);
        d.key(Key::P, Modifiers::ALT);
        assert_eq!(parents(&d), [None; 5], "{}", d.st.status);
        d.st.select_column(0);
        d.key(Key::P, ctrl);
        assert!(parents(&d) == [None; 5] && d.st.status.contains("parent last"));
    }
    #[test]
    fn delete_and_backspace_remove_what_was_selected_last() {
        let mut d = Desk::new();
        for _ in 0..2 { d.st.add_layer(LevelKind::Vector) }
        (d.st.project.width, d.st.project.height) = (4, 4);
        d.st.project.new_drawing(2, 0);
        // Frames first.
        d.st.sheet.sel = Some(timeline::Sel { col: 2, to: 2, a: 0, b: 0 });
        d.key(Key::Backspace, Modifiers::NONE);
        assert!(d.st.project.columns[2].cells.is_empty() && d.st.project.columns.len() == 3);
        // A layer clicked in the header goes with Delete.
        d.st.select_column(1);
        d.st.sheet.layers = [d.st.project.columns[1].obj].into();
        d.st.sheet.layer_focus = true;
        d.key(Key::Delete, Modifiers::NONE);
        assert_eq!(d.st.project.columns.len(), 2);
        // Then a group with what it holds.
        d.st.select_column(1);
        d.st.new_group(true);
        d.st.sheet.layer_focus = true;
        d.key(Key::Backspace, Modifiers::NONE);
        assert!(d.st.project.groups.is_empty() && d.st.project.columns.len() == 1);
        assert!(crate::shortcuts::all().iter().any(|x| x.default.is_some_and(|b| b.key == Key::Backspace)), "listed among the shortcuts");
    }

    #[test]
    fn the_splash_screen_lists_recent_scenes_with_pictures() {
        let dir = std::env::temp_dir().join(format!("t2rs-recent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut d = Desk::new();
        (d.st.project.width, d.st.project.height, d.st.project.fps) = (64, 36, 12.0);
        let f = dir.join("walk cycle.t2rs");
        io::save(&d.st.project, &f).unwrap();
        // A scene saved before previews: only the scene inside.
        let old = dir.join("old.t2rs");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&old).unwrap());
        z.start_file("project.json", zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut z, &serde_json::to_vec(&d.st.project).unwrap()).unwrap();
        z.finish().unwrap();
        d.st.prefs.recent = vec![f.clone(), old.clone()];
        d.st.setup = Some(crate::dialogs::Setup::of(&d.st.project, crate::dialogs::Purpose::Splash));
        d.settle();
        let Desk { st, ws, b, .. } = &mut d;
        let shapes = b.ctx.run(window(1400.0, 900.0, vec![]), |ctx| ws.show(ctx, st, &mut |_, _| {}));
        let texts: Vec<String> = shapes.shapes.iter().filter_map(|s| match &s.shape { egui::Shape::Text(t) => Some(t.galley.text().to_string()), _ => None }).collect();
        assert!(texts.iter().any(|t| t.starts_with("12 fps  ·  ")), "{texts:?}");
        assert!(texts.iter().filter(|t| t.starts_with("12 fps  ·  ")).count() == 2, "older scenes too: {texts:?}");
        assert!(io::peek(&old).unwrap().png.is_none() && io::peek(&f).unwrap().png.is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_first_layer_at_launch_is_of_the_default_type() {
        for k in LevelKind::ALL {
            let mut st = Studio::new();
            (st.prefs.layer_kind, st.prefs.onion_new_layers) = (k, false);
            st.begin(Project::new());
            assert_eq!((st.project.columns.len(), st.active_kind(), st.project.columns[0].onion), (1, Some(k), false));
            assert!(st.untouched(), "nothing to save yet");
            assert_eq!(st.obj, st.project.columns[0].obj, "and it is the active one");
        }
    }
    #[test]
    fn new_layers_follow_the_default_layer_type() {
        let mut d = Desk::new();
        d.st.prefs.layer_kind = LevelKind::Vector;
        d.key(Key::N, Modifiers::ALT);
        assert_eq!(d.st.active_kind(), Some(LevelKind::Vector), "the New layer shortcut");
        d.st.add_layer(LevelKind::Toonz);
        assert_eq!(d.st.active_kind(), Some(LevelKind::Toonz), "any kind can still be made on purpose");
        d.st.prefs.layer_kind = LevelKind::Toonz;
        let s = crate::dialogs::Setup::of(&d.st.project, crate::dialogs::Purpose::New);
        d.st.create(&s);
        assert_eq!((d.st.project.columns.len(), d.st.active_kind()), (1, Some(LevelKind::Toonz)), "and the first layer of a new document");
        let q: Prefs = serde_json::from_str(&serde_json::to_string(&d.st.prefs).unwrap()).unwrap();
        assert_eq!(q.layer_kind, LevelKind::Toonz);
        assert!(Prefs::default().layer_kind == LevelKind::Raster);
    }

    #[test]
    fn lifting_the_pen_ends_the_stroke_where_it_was() {
        let (mut st, mut b) = view(LevelKind::Raster, Tool::Brush);
        let t = Editor::Viewport;
        let p = |x: f32, y: f32| { let q = at(x, y); egui::pos2(q.0, q.1) };
        b.frame(&mut st, t, vec![egui::Event::PointerMoved(p(-300.0, -150.0))]);
        b.frame(&mut st, t, vec![egui::Event::PointerButton { pos: p(-300.0, -150.0), button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        for i in 1..=8 { b.frame(&mut st, t, vec![egui::Event::PointerMoved(p(-300.0 + 10.0 * i as f32, -150.0))]) }
        // A pen leaving the tablet: the pointer is gone in the same frame as the release.
        b.frame(&mut st, t, vec![egui::Event::PointerButton { pos: p(-220.0, -150.0), button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }, egui::Event::PointerGone]);
        b.frame(&mut st, t, vec![egui::Event::PointerGone]);
        let ink = |x: u32, y: u32| match st.project.drawing(0, 0) { Some(Drawing::Raster(r)) => r.px[((y * r.w + x) * 4 + 3) as usize], _ => 0 };
        assert!(ink(150, 50) > 0, "the stroke is there");
        for (x, y) in [(400, 200), (300, 120), (200, 80)] { assert_eq!(ink(x, y), 0, "nothing runs to the centre ({x}, {y})") }
    }
    /// Farthest ink to the right in a drawing of any kind, on the stage.
    fn ink_end(st: &Studio) -> f32 {
        let far = |w: u32, on: &dyn Fn(usize) -> bool, n: usize| (0..n).filter(|i| on(*i)).map(|i| (i % w as usize) as f32).fold(0.0, f32::max) - w as f32 / 2.0;
        match st.project.drawing(st.col, st.frame) {
            Some(Drawing::Raster(r)) => { let p = r.px.full(); far(r.w, &|i| p[i * 4 + 3] > 20, p.len() / 4) }
            Some(Drawing::Toonz(c)) => { let p = c.px.full(); far(c.w, &|i| crate::raster_tools::unpack(p[i]).2 < 235, p.len()) }
            Some(Drawing::Vector(v)) => v.strokes.iter().flat_map(|s| s.pts.iter()).map(|p| p[0]).fold(f32::MIN, f32::max),
            _ => f32::MIN,
        }
    }
    #[test]
    fn a_quick_stroke_stops_where_the_pen_lifts() {
        use egui::{Event, PointerButton, TouchPhase};
        #[derive(Clone, Copy, PartialEq, Debug)]
        enum Pen { Ink, Wintab, Mouse }
        // The pen draws from -300 to 0 and lifts there, still flying on to the right. `late`:
        // the pressure is already gone but the button comes up some samples later. `one`: the
        // whole flight reaches the app in the same frame as the lift.
        let end = |kind: LevelKind, pen: Pen, late: bool, one: bool, step: f32| {
            let (mut st, mut b) = view(kind, Tool::Brush);
            if kind != LevelKind::Vector { let s = smooth(&st); st.pick_brush(s); st.brushes[s].size = 6.0 }
            st.opt.size = 6.0;
            st.opt.pressure = true;
            let t = Editor::Viewport;
            let p = |x: f32| { let q = at(x, 0.0); egui::pos2(q.0, q.1) };
            let touch = |phase, x, force| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase, pos: p(x), force };
            let button = |x, pressed| Event::PointerButton { pos: p(x), button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            // A sample as it reaches the app: Windows Ink says the touch, then the move.
            let to = |x: f32, f: f32| if pen == Pen::Ink { vec![touch(TouchPhase::Move, x, (f > 0.0).then_some(f)), Event::PointerMoved(p(x))] } else { vec![Event::PointerMoved(p(x))] };
            let mut frame = |events: Vec<Event>, tab: Vec<f32>| { if pen == Pen::Wintab { st.view.wintab = tab } b.frame(&mut st, t, events) };
            frame(vec![Event::PointerMoved(p(-300.0))], vec![0.0]);
            let mut down = if pen == Pen::Ink { vec![touch(TouchPhase::Start, -300.0, Some(0.5)), Event::PointerMoved(p(-300.0))] } else { vec![] };
            down.push(button(-300.0, true));
            frame(down, vec![0.5]);
            let n = (300.0 / step) as i32;
            for i in 1..=n { frame(to(-300.0 + i as f32 * step, 0.5), vec![0.5, 0.5]) }
            let mut x = 0.0;
            let mut last = vec![];
            if late { for _ in 0..3 { x += step; if one { last.extend(to(x, 0.0)) } else { frame(to(x, 0.0), vec![0.0, 0.0]) } } }
            if pen == Pen::Ink { last.push(touch(TouchPhase::End, x, None)) }
            last.push(button(x, false));
            if pen == Pen::Ink { last.push(Event::PointerGone) }
            for _ in 0..4 { x += step; let e = to(x, 0.0); if one { last.extend(e) } else { frame(std::mem::take(&mut last), vec![0.0]); last = e } }
            frame(last, vec![0.0, 0.0]);
            frame(vec![], vec![]);
            ink_end(&st)
        };
        let mut wrong = vec![];
        for kind in [LevelKind::Raster, LevelKind::Toonz, LevelKind::Vector] {
            for pen in [Pen::Ink, Pen::Wintab, Pen::Mouse] {
                for late in [false, true] {
                    // A mouse has no pressure to lose before its button.
                    if late && pen == Pen::Mouse { continue }
                    for one in [false, true] {
                        for step in [5.0, 50.0] {
                            let x = end(kind, pen, late, one, step);
                            if !(-8.0..=5.0).contains(&x) { wrong.push(format!("{kind:?} {pen:?} late={late} one={one} step={step}: {x}")) }
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "the pen lifted at 0:\n{}", wrong.join("\n"));
    }
    #[test]
    fn strokes_received_together_stay_apart() {
        use egui::{Event, PointerButton, TouchPhase};
        let p = |x: f32, y: f32| { let q = at(x, y); egui::pos2(q.0, q.1) };
        let button = |x, y, pressed| Event::PointerButton { pos: p(x, y), button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let go = |x, y| Event::PointerMoved(p(x, y));
        let ink = |st: &Studio, x: f32, y: f32| match st.project.drawing(0, 0) { Some(Drawing::Raster(r)) => r.px[(((y as i32 + r.h as i32 / 2) * r.w as i32 + x as i32 + r.w as i32 / 2) * 4 + 3) as usize], _ => 0 };
        let set = || { let (mut st, b) = view(LevelKind::Raster, Tool::Brush); let s = smooth(&st); st.pick_brush(s); st.brushes[s].size = 6.0; (st, b) };
        // Two strokes of a quick hatching, in one slow frame.
        let (mut st, mut b) = set();
        b.frame(&mut st, Editor::Viewport, vec![go(-200.0, -100.0)]);
        b.frame(&mut st, Editor::Viewport, vec![
            button(-200.0, -100.0, true), go(-100.0, -100.0), go(0.0, -100.0), button(0.0, -100.0, false),
            go(0.0, 0.0), go(-200.0, 100.0), button(-200.0, 100.0, true), go(-100.0, 100.0), go(0.0, 100.0), button(0.0, 100.0, false), go(150.0, 100.0),
        ]);
        b.frame(&mut st, Editor::Viewport, vec![]);
        for y in [-100.0, 100.0] { for x in [-190.0, -50.0, -5.0] { assert!(ink(&st, x, y) > 100, "drawn at {x}, {y}") } }
        for (x, y) in [(0.0, -50.0), (0.0, 0.0), (-100.0, 50.0), (-100.0, 0.0), (75.0, 100.0)] { assert_eq!(ink(&st, x, y), 0, "nothing between them at {x}, {y}") }
        // A touch that gets too light on the way, then presses again: the line keeps its turn.
        let (mut st, mut b) = set();
        let touch = |phase, x, y, force| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase, pos: p(x, y), force };
        st.opt.pressure = true;
        let t = Editor::Viewport;
        b.frame(&mut st, t, vec![go(-200.0, -100.0)]);
        b.frame(&mut st, t, vec![touch(TouchPhase::Start, -200.0, -100.0, Some(0.5)), go(-200.0, -100.0), button(-200.0, -100.0, true)]);
        for (x, y, f) in [(-100.0, -100.0, Some(0.5)), (-50.0, -100.0, None), (0.0, -100.0, None), (0.0, -50.0, None), (0.0, 0.0, Some(0.5)), (0.0, 50.0, Some(0.5))] {
            b.frame(&mut st, t, vec![touch(TouchPhase::Move, x, y, f), go(x, y)]);
        }
        b.frame(&mut st, t, vec![touch(TouchPhase::End, 0.0, 50.0, None), button(0.0, 50.0, false), Event::PointerGone]);
        b.frame(&mut st, t, vec![]);
        let near = |x: f32, y: f32| (-4..=4).any(|dx| (-4..=4).any(|dy| ink(&st, x + dx as f32, y + dy as f32) > 60));
        assert!(near(-75.0, -100.0) && near(-25.0, -100.0) && near(0.0, -50.0), "the light part is there");
        assert!(!near(-50.0, -50.0), "no short cut across it");
    }
    #[test]
    fn a_brush_is_chosen_on_press() {
        let mut d = Desk::new();
        d.settle();
        let card = d.card(crate::areas::Side::Brushes);
        let at = egui::pos2(card.center().x, card.min.y + 32.0 + 5.0 + 34.0 + 40.0 + 30.0);
        let before = d.st.brush_index();
        // A pen tap that moves: a drag rather than a click.
        d.drag(at, at + egui::vec2(14.0, 3.0));
        assert_ne!(d.st.brush_index(), before, "the brush under the pen is chosen");
        let i = d.st.brush_index();
        let (mut st, mut b) = view(LevelKind::Raster, Tool::Brush);
        st.pick_brush(i);
        b.go(&mut st, (-100.0, 0.0), (100.0, 0.0));
        assert!(inked(&st) > 0);
        let name = d.st.brushes[i].name.clone();
        d.st.add_layer(LevelKind::Vector);
        d.st.pick_brush(0);
        d.settle();
        assert!(!name.is_empty());
    }

    fn cm(st: &Studio) -> crate::raster_tools::Cm {
        match st.project.drawing(0, 0) { Some(Drawing::Toonz(c)) => (**c).clone(), _ => panic!("no Toon Raster drawing") }
    }
    /// A preset with a deep grain, or the first one.
    fn grainy(st: &Studio) -> usize { st.brushes.iter().position(|b| b.grain.is_some() && b.grain_depth > 0.5).unwrap() }
    /// A preset without grain.
    fn smooth(st: &Studio) -> usize { st.brushes.iter().position(|b| b.grain.is_none() && b.hardness > 0.7 && b.blend == crate::brush_engine::Blend::Normal).unwrap() }
    #[test]
    fn toon_raster_paints_with_the_brush_presets() {
        use crate::raster_tools::{unpack, Cm};
        let draw = |i: usize| {
            let (mut st, mut b) = view(LevelKind::Toonz, Tool::Brush);
            st.pick_brush(i);
            st.brushes[i].size = 30.0;
            b.go(&mut st, (-150.0, 0.0), (150.0, 0.0));
            st
        };
        let g = grainy(&Studio::new());
        let (plain, mut st) = (draw(smooth(&Studio::new())), draw(g));
        let (a, c) = (cm(&plain), cm(&st));
        assert_ne!(a.px, c.px, "each preset has its own look");
        // Every covered pixel is palette ink in the current style, and the grain leaves soft tones.
        let inked: Vec<usize> = (0..c.px.len()).filter(|i| unpack(c.px[*i]).2 < 255).collect();
        assert!(inked.len() > 2000, "{}", inked.len());
        assert!(inked.iter().all(|i| unpack(c.px[*i]).0 == 1));
        let soft = inked.iter().filter(|i| (20..235).contains(&unpack(c.px[**i]).2)).count();
        assert!(soft > inked.len() / 10, "textured, not a hard line: {soft} of {}", inked.len());
        // Recolouring the style recolours the stroke, texture and all.
        let old = c.bytes(&st.palette());
        st.palette_mut().unwrap()[0] = [20, 160, 60, 255];
        let new = c.bytes(&st.palette());
        for i in &inked { assert!(old[i * 4..i * 4 + 4] != new[i * 4..i * 4 + 4] || unpack(c.px[*i]).2 > 250) }
        let full = *inked.iter().min_by_key(|i| unpack(c.px[**i]).2).unwrap();
        assert_eq!(&new[full * 4..full * 4 + 4], &Cm::color(c.px[full], &st.palette()));
        assert!(new[full * 4 + 1] > old[full * 4 + 1] + 60, "the densest ink turns green: {:?} → {:?}", &old[full * 4..full * 4 + 4], &new[full * 4..full * 4 + 4]);
    }
    #[test]
    fn toon_raster_eraser_and_sizing_follow_the_brush() {
        use crate::raster_tools::unpack;
        let (mut st, mut b) = view(LevelKind::Toonz, Tool::Brush);
        let (g, s) = (grainy(&st), smooth(&st));
        st.pick_brush(s);
        st.brushes[s].size = 30.0;
        b.go(&mut st, (-150.0, 0.0), (150.0, 0.0));
        let ink = |st: &Studio, x0: u32, x1: u32| { let c = cm(st); (x0..x1).flat_map(|x| (180..220).map(move |y| (x, y))).filter(|(x, y)| unpack(c.px[(y * c.w + x) as usize]).2 < 128).count() };
        let (mid, side) = (ink(&st, 380, 420), ink(&st, 280, 320));
        assert!(mid > 500 && side > 500);
        // The eraser takes coverage away with its brush, only where it goes.
        st.tool = Tool::Eraser;
        st.pick_brush(s);
        st.brushes[s].size = 50.0;
        b.go(&mut st, (-30.0, 0.0), (30.0, 0.0));
        assert!(ink(&st, 380, 420) < mid / 10, "{}", ink(&st, 380, 420));
        assert_eq!(ink(&st, 280, 320), side);
        // An eraser using a textured stamp leaves some grain behind.
        let (mut t, mut b) = view(LevelKind::Toonz, Tool::Brush);
        t.pick_brush(s);
        t.brushes[s].size = 30.0;
        b.go(&mut t, (-150.0, 0.0), (150.0, 0.0));
        t.tool = Tool::Eraser;
        t.pick_brush(g);
        (t.brushes[g].erase_own, t.brushes[g].size) = (true, 50.0);
        b.go(&mut t, (-30.0, 0.0), (30.0, 0.0));
        assert_ne!(cm(&t).px, cm(&st).px, "its own stamp and grain");
        // Hold-B / hold-E sizing reaches the preset on Toon Raster layers.
        for tool in [Tool::Brush, Tool::Eraser] {
            st.tool = tool;
            crate::canvas::set_tool_size(&mut st, 77.0);
            assert_eq!((crate::canvas::tool_size(&st), st.brushes[s].size), (77.0, 77.0));
        }
        st.tool = Tool::PaintBrush;
        crate::canvas::set_tool_size(&mut st, 12.0);
        assert_eq!((st.opt.size, st.brushes[s].size), (12.0, 77.0), "the paint brush keeps its own size");
        // Switching presets mid-session changes the next stroke at once.
        st.tool = Tool::Brush;
        st.pick_brush(g);
        st.brushes[g].size = 30.0;
        let before = cm(&st).px;
        b.go(&mut st, (-150.0, 80.0), (150.0, 80.0));
        let c = cm(&st);
        let row: Vec<u32> = (100..700).map(|x| unpack(c.px[(280 * c.w + x) as usize]).2).collect();
        assert!(row.iter().any(|t| (20..235).contains(t)), "the grainy preset, not the previous one");
        assert_ne!(before, c.px);
    }
    #[test]
    fn toon_raster_fill_works_inside_textured_lines() {
        let (mut st, mut b) = view(LevelKind::Toonz, Tool::Brush);
        let g = grainy(&st);
        st.pick_brush(g);
        st.brushes[g].size = 14.0;
        for (p, q) in [((-80.0, -60.0), (80.0, -60.0)), ((80.0, -60.0), (80.0, 60.0)), ((80.0, 60.0), (-80.0, 60.0)), ((-80.0, 60.0), (-80.0, -60.0))] { b.go(&mut st, p, q) }
        st.tool = Tool::Fill;
        st.opt.gap = 4;
        st.palette_mut().unwrap().extend([[40, 40, 40, 255], [200, 45, 45, 255]]);
        st.pick_style(2);
        b.go(&mut st, (0.0, 0.0), (0.0, 0.0));
        let f = crate::render::render_frame(&st.project, 0, 1.0, true);
        let px = |x: u32, y: u32| { let p = f.pixel(x, y).unwrap(); [p.red(), p.green(), p.blue()] };
        assert_eq!(px(400, 200), [200, 45, 45], "filled");
        assert_eq!(px(400, 60), [255, 255, 255], "leaked");
        assert_eq!(px(200, 200), [255, 255, 255], "leaked");
        let c = cm(&st);
        assert!(c.px.full().iter().any(|p| crate::raster_tools::unpack(*p).0 == 1), "the ink lines stay");
    }

    #[test]
    fn one_picker_for_the_layer_and_the_image() {
        use crate::shortcuts::{all, perform, Action};
        let (mut st, mut b) = view(LevelKind::Raster, Tool::Brush);
        st.color = [200, 45, 45, 255];
        b.go(&mut st, (-60.0, 0.0), (60.0, 0.0));
        st.add_layer(LevelKind::Raster);
        let mut ws = crate::areas::Workspace::new();
        // Nothing on the active layer there: only the image has the line below.
        st.color = [1, 2, 3, 255];
        perform(Action::Tool(Tool::StylePicker), &mut st, &mut ws);
        b.go(&mut st, (0.0, 0.0), (0.0, 0.0));
        assert_eq!(st.color, [1, 2, 3, 255]);
        perform(Action::PickImage, &mut st, &mut ws);
        assert!(st.tool == Tool::StylePicker && Action::PickImage.active(&st) && !Action::Tool(Tool::StylePicker).active(&st));
        b.go(&mut st, (0.0, 0.0), (0.0, 0.0));
        assert_eq!(st.color, [200, 45, 45, 255]);
        // Back from the brush, the tool keeps its choice; K puts it on the layer again.
        st.set_tool(Tool::Brush);
        st.set_tool(Tool::StylePicker);
        assert!(st.opt.pick_image);
        perform(Action::Tool(Tool::StylePicker), &mut st, &mut ws);
        assert!(!st.opt.pick_image);
        assert!(all().iter().any(|d| d.id == "ToolRgbPicker" && d.action == Action::PickImage), "older pies and shortcuts");
    }

    /// A closed box drawn with a preset, filled inside by a drag. Says whether the fill stayed
    /// in, and whether it touches the line (no unfilled halo along it).
    fn fill_in_box(kind: LevelKind, preset: &str, all_layers: bool) -> (bool, bool) {
        let (mut st, mut b) = view(kind, Tool::Brush);
        let i = st.brushes.iter().position(|b| b.name == preset).unwrap_or_else(|| panic!("{preset}"));
        st.pick_brush(i);
        st.color = [0, 0, 0, 255];
        // Crossing at the corners, so tapered ends leave no gap.
        for (p, q) in [((-170.0, -80.0), (170.0, -80.0)), ((120.0, -130.0), (120.0, 130.0)), ((170.0, 80.0), (-170.0, 80.0)), ((-120.0, 130.0), (-120.0, -130.0))] { b.go(&mut st, p, q) }
        // Ink of the line, as drawn: alpha on Raster, coverage on Toon Raster.
        let ink: Vec<u8> = match st.project.drawing(0, 0) {
            Some(Drawing::Raster(r)) => r.px.full().chunks(4).map(|p| p[3]).collect(),
            Some(Drawing::Toonz(c)) => c.px.full().iter().map(|p| 255 - crate::raster_tools::unpack(*p).2 as u8).collect(),
            _ => panic!(),
        };
        if all_layers { st.add_layer(kind); st.project.new_drawing(st.col, 0); st.opt.fill_all = true }
        st.tool = Tool::Fill;
        st.color = [200, 40, 40, 255];
        b.go(&mut st, (-30.0, 0.0), (30.0, 10.0));
        let w = 800u32;
        let filled = |x: u32, y: u32| match st.project.drawing(st.col, 0) {
            // Painted, or filled behind the soft ink: opaque where it was not.
            Some(Drawing::Raster(r)) => { let a = r.px[((y * w + x) * 4 + 3) as usize]; a >= 250 && (all_layers || ink[(y * w + x) as usize] < 250) }
            Some(Drawing::Toonz(c)) => crate::raster_tools::unpack(c.px[(y * w + x) as usize]).1 != 0,
            _ => false,
        };
        let outside = [(400u32, 20u32), (400, 380), (20, 200), (780, 200), (250, 100), (560, 310)].iter().any(|(x, y)| filled(*x, *y));
        let mut touches = true;
        for y in [150u32, 200, 250] {
            let line = (400u32..600).find(|x| ink[(y * w + x) as usize] > crate::raster_tools::INK).unwrap_or(520);
            let reach = (400u32..600).take_while(|x| filled(*x, y)).last().unwrap_or(0);
            touches &= reach + 1 >= line;
        }
        (!outside, touches)
    }
    #[test]
    fn the_bucket_stops_at_soft_and_grainy_strokes() {
        let mut bad = vec![];
        for kind in [LevelKind::Raster, LevelKind::Toonz] {
            for preset in ["HB Pencil", "2B Soft Pencil", "6B Shading", "Mechanical Pencil", "Coloured Pencil", "Willow Charcoal", "Charcoal Block", "Conté", "Pastel", "Dry Ink", "G-Pen", "Marker", "Studio Pen"] {
                for all in [false, true] {
                    let (stays, reaches) = fill_in_box(kind, preset, all);
                    if !stays || !reaches { bad.push(format!("{kind:?} {preset} all layers {all}: stays in {stays}, reaches the line {reaches}")) }
                }
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("
"));
    }
    #[test]
    fn dragging_the_bucket_fills_each_area_and_never_the_lines() {
        // Two boxes side by side, sharing their middle line.
        let boxes = |st: &mut Studio, b: &mut Bench| {
            for (p, q) in [((-175.0, -60.0), (175.0, -60.0)), ((175.0, 60.0), (-175.0, 60.0)), ((-160.0, -70.0), (-160.0, 70.0)), ((0.0, -70.0), (0.0, 70.0)), ((160.0, -70.0), (160.0, 70.0))] { b.go(st, p, q) }
        };
        // Raster.
        let (mut st, mut b) = view(LevelKind::Raster, Tool::Brush);
        let s = smooth(&st);
        st.pick_brush(s);
        st.brushes[s].size = 8.0;
        st.color = [0, 0, 0, 255];
        boxes(&mut st, &mut b);
        let raster = |st: &Studio| match st.project.drawing(0, 0) { Some(Drawing::Raster(r)) => (**r).clone(), _ => panic!() };
        let line = raster(&st);
        let at = |r: &crate::model::Raster, x: u32, y: u32| { let i = ((y * r.w + x) * 4) as usize; [r.px[i], r.px[i + 1], r.px[i + 2], r.px[i + 3]] };
        st.tool = Tool::Fill;
        st.color = [200, 40, 40, 255];
        // Swept across both boxes, over the middle line.
        b.go(&mut st, (-80.0, 0.0), (80.0, 0.0));
        let r = raster(&st);
        assert_eq!(at(&r, 320, 200), [200, 40, 40, 255], "left area");
        assert_eq!(at(&r, 480, 200), [200, 40, 40, 255], "right area");
        assert_eq!(at(&r, 600, 200)[3], 0, "outside stays empty");
        // The solid core of the line keeps its ink; its soft edge is filled behind, never over.
        let mut core = 0;
        for x in 390..=410 {
            let (was, now) = (at(&line, x, 200), at(&r, x, 200));
            if was[3] == 255 { assert_eq!(now, was, "ink at x {x}"); core += 1 }
            else if was[3] > 40 { assert!(now[0] < 200, "the edge at x {x} is not painted over: {now:?}") }
        }
        assert!(core >= 3, "the line is there");
        // Toon Raster.
        let (mut st, mut b) = view(LevelKind::Toonz, Tool::Brush);
        let s = smooth(&st);
        st.pick_brush(s);
        st.brushes[s].size = 8.0;
        boxes(&mut st, &mut b);
        let inks = cm(&st).px.full().iter().filter(|p| crate::raster_tools::unpack(**p).0 != 0).count();
        st.tool = Tool::Fill;
        st.palette_mut().unwrap().extend([[40, 40, 40, 255], [200, 45, 45, 255]]);
        st.pick_style(2);
        b.go(&mut st, (-80.0, 0.0), (80.0, 0.0));
        let c = cm(&st);
        let paint = |x: u32, y: u32| crate::raster_tools::unpack(c.px[(y * c.w + x) as usize]).1;
        assert_eq!((paint(320, 200), paint(480, 200), paint(600, 200)), (3, 3, 0));
        assert_eq!(c.px.full().iter().filter(|p| crate::raster_tools::unpack(**p).0 != 0).count(), inks, "no line was recoloured or removed");
        assert!(c.px.full().iter().all(|p| { let (k, _, t) = crate::raster_tools::unpack(*p); k == 0 || t == 255 || k != 3 }), "lines keep their style");
    }
    #[test]
    fn the_bucket_can_fill_under_the_lines_of_other_layers() {
        // Ink on one layer, an empty paint layer under it, active.
        let (mut st, mut b) = view(LevelKind::Raster, Tool::Brush);
        let s = smooth(&st);
        st.pick_brush(s);
        st.brushes[s].size = 8.0;
        st.color = [0, 0, 0, 255];
        for (p, q) in [((-110.0, -60.0), (110.0, -60.0)), ((110.0, 60.0), (-110.0, 60.0)), ((-100.0, -70.0), (-100.0, 70.0)), ((100.0, -70.0), (100.0, 70.0))] { b.go(&mut st, p, q) }
        let ink = st.col;
        st.add_layer(LevelKind::Raster);
        let paint = st.col;
        assert_ne!(ink, paint);
        st.tool = Tool::Fill;
        st.color = [40, 120, 220, 255];
        let filled = |st: &Studio, x: u32, y: u32| match st.project.drawing(paint, 0) { Some(Drawing::Raster(r)) => r.px[((y * r.w + x) * 4 + 3) as usize], _ => 0 };
        let before = st.project.drawing(ink, 0).cloned().map(|d| match d { Drawing::Raster(r) => r.px.full().into_owned(), _ => vec![] });
        // Sampling all layers: the ink layer's box bounds the fill painted on this layer.
        st.opt.fill_all = true;
        b.go(&mut st, (0.0, 0.0), (0.0, 0.0));
        assert_eq!(filled(&st, 400, 200), 255, "inside the box");
        assert_eq!(filled(&st, 600, 200), 0, "outside stays empty");
        // Under the soft edge of the line the fill goes on: no gap shows between colour and ink.
        let ink_a = |x: u32| match st.project.drawing(ink, 0) { Some(Drawing::Raster(r)) => r.px[((200 * r.w + x) * 4 + 3) as usize], _ => 0 };
        for x in 300..=320 { if ink_a(x) < 250 { assert!(filled(&st, x, 200) > 0, "gap at x {x} (ink {})", ink_a(x)) } }
        let after = st.project.drawing(ink, 0).cloned().map(|d| match d { Drawing::Raster(r) => r.px.full().into_owned(), _ => vec![] });
        assert!(before == after, "the ink layer is untouched");
        // Active layer only: nothing on this layer bounds it.
        st.project.drawing_mut(paint, 0).and_then(|d| d.edit_raster()).unwrap().px.edit().fill(0);
        st.opt.fill_all = false;
        b.go(&mut st, (0.0, 0.0), (0.0, 0.0));
        assert_eq!(filled(&st, 600, 200), 255, "the whole layer");
        // A hidden layer bounds nothing.
        st.project.drawing_mut(paint, 0).and_then(|d| d.edit_raster()).unwrap().px.edit().fill(0);
        st.opt.fill_all = true;
        st.project.columns[ink].visible = false;
        b.go(&mut st, (0.0, 0.0), (0.0, 0.0));
        assert_eq!(filled(&st, 600, 200), 255);
    }
    #[test]
    fn stepped_curves_hold_values_for_n_frames() {
        let mut c = crate::curve::Channel::new("x", [255, 0, 0], 0.0, -1000.0, 1000.0);
        c.set_key(0.0, 0.0);
        c.set_key(12.0, 120.0);
        for k in &mut c.keys { k.interp = crate::curve::Interp::Linear }
        assert!((c.eval(3.0) - 30.0).abs() < 1e-3, "continuous");
        c.step = 2.0;
        assert_eq!(c.eval(3.0), c.eval(2.0), "on twos");
        assert!((c.eval(4.0) - 40.0).abs() < 1e-3);
        c.step = 3.0;
        assert_eq!([c.eval(3.0), c.eval(4.0), c.eval(5.0)], [c.eval(3.0); 3], "on threes");
        let back: crate::curve::Channel = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.step, 3.0);
        // Older files have no step: continuous.
        let mut v: serde_json::Value = serde_json::to_value(&c).unwrap();
        v.as_object_mut().unwrap().remove("step");
        assert_eq!(serde_json::from_value::<crate::curve::Channel>(v).unwrap().step, 0.0);
    }
    #[test]
    fn export_dialog_basic_and_advanced() {
        use crate::io::{ExportOptions, Format};
        let (mut st, b) = (demo(), Bench::new());
        let frame = |st: &mut Studio, ev: Vec<egui::Event>| { let _ = b.ctx.run(window(1400.0, 900.0, ev), |ctx| crate::panels::export_window(ctx, st)); };
        st.ask_export();
        assert!(st.export.as_ref().is_some_and(|o| o.path.extension().is_some_and(|e| e == "png")), "a destination is proposed");
        for advanced in [false, true] {
            for f in Format::ALL {
                for _ in 0..3 {
                    let o = st.export.as_mut().unwrap();
                    (o.format, o.advanced, o.transparent, o.per_layer) = (f, advanced, true, advanced);
                    frame(&mut st, vec![]);
                }
                assert!(st.export.is_some() && st.job.is_none(), "{f:?} stays open until asked");
            }
        }
        // One compact size in both views, whatever is shown.
        let rect = |st: &mut Studio, advanced: bool| {
            st.export.as_mut().unwrap().advanced = advanced;
            st.export.as_mut().unwrap().format = Format::Mp4;
            for _ in 0..3 { frame(st, vec![]) }
            b.ctx.memory(|m| m.area_rect(egui::Id::new("export-window"))).unwrap()
        };
        let (basic, adv) = (rect(&mut st, false), rect(&mut st, true));
        assert!((basic.size() - adv.size()).length() < 1.0 && adv.height() < 700.0, "{basic:?} {adv:?}");
        // Save and export: the scene is on disk, then the pictures are written.
        let dir = std::env::temp_dir().join(format!("aninim-save-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        st.path = Some(dir.join("scene.anm"));
        let o = st.export.as_mut().unwrap();
        (o.format, o.advanced, o.per_layer, o.path, o.frames) = (Format::PngSequence, false, false, dir.join("out.png"), crate::io::Frames::Custom(0, 0));
        for _ in 0..3 { frame(&mut st, vec![]) }
        let r = b.ctx.memory(|m| m.area_rect(egui::Id::new("export-window"))).unwrap();
        let q = r.right_bottom() - egui::vec2(200.0, 33.0);
        frame(&mut st, vec![egui::Event::PointerMoved(q)]);
        for pressed in [true, false] { frame(&mut st, vec![egui::Event::PointerButton { pos: q, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]) }
        assert!(st.export.is_none(), "exporting");
        assert!(dir.join("scene.anm").is_file() && st.project == st.saved, "and saved");
        for _ in 0..200 { if st.job.is_none() { break } std::thread::sleep(std::time::Duration::from_millis(20)); frame(&mut st, vec![]) }
        assert!(st.job.is_none() && dir.join("out.0001.png").is_file(), "{}", st.status);
        assert!(st.exported.as_ref().is_some_and(|r| r.is_ok()) && st.dialog(), "it says so, and offers the folder");
        std::fs::remove_dir_all(&dir).unwrap();
        st.ask_export();
        // Closing keeps the settings for next time.
        st.export.as_mut().unwrap().format = Format::Gif;
        frame(&mut st, vec![egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        assert!(st.export.is_none() && st.last_export.as_ref().is_some_and(|o| o.format == Format::Gif));
        st.ask_export();
        assert_eq!(st.export.as_ref().unwrap().format, Format::Gif);
        // Viewer helpers never reach the pictures.
        let o = ExportOptions::new(&st.project);
        let plain = crate::io::render_out(&st.project, &o, 1);
        (st.view.light, st.view.onion, st.view.grid) = (true, true, true);
        st.view.marks.extend([-1, 1]);
        assert!(crate::io::render_out(&st.project, &o, 1) == plain);
    }

    impl Bench {
        /// A middle-button drag, by these steps, with these keys held.
        fn middle(&mut self, st: &mut Studio, tab: Editor, at: egui::Pos2, steps: &[egui::Vec2], mods: Modifiers) {
            self.mods = mods;
            let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Middle, pressed, modifiers: mods };
            self.frame(st, tab, vec![egui::Event::PointerMoved(at)]);
            self.frame(st, tab, vec![button(at, true)]);
            let mut p = at;
            for d in steps { p += *d; self.frame(st, tab, vec![egui::Event::PointerMoved(p)]) }
            self.frame(st, tab, vec![button(p, false)]);
            self.frame(st, tab, vec![]);
            self.mods = Modifiers::NONE;
        }
    }
    #[test]
    fn ctrl_middle_drag_zooms_and_middle_drag_pans() {
        let right = [egui::vec2(10.0, 0.0); 8];
        let up = [egui::vec2(0.0, -10.0); 8];
        // Viewport: zoom about the point where the drag began.
        let (mut st, mut b) = view(LevelKind::Raster, Tool::Brush);
        let z0 = st.view.zoom;
        let at = egui::pos2(at(100.0, 50.0).0, at(100.0, 50.0).1);
        b.middle(&mut st, Editor::Viewport, at, &right, CTRL);
        let z1 = st.view.zoom;
        assert!(z1 > z0 * 1.3, "right zooms in: {z0} → {z1}");
        assert!(st.project.drawing(0, 0).is_none(), "nothing is drawn");
        // The point under the start stays under it: scene point = (screen - centre - pan) / zoom.
        let rect_c = egui::pos2(600.0, 400.0);
        let before = (at - rect_c) / z0;
        let after = (at - rect_c - st.view.pan) / z1;
        assert!((before - after).length() < 0.5, "{before:?} {after:?}");
        b.middle(&mut st, Editor::Viewport, at, &[egui::vec2(0.0, 10.0); 8], CTRL);
        assert!(st.view.zoom < z1, "down zooms out");
        let (z, pan) = (st.view.zoom, st.view.pan);
        b.middle(&mut st, Editor::Viewport, at, &right, Modifiers::NONE);
        assert!(st.view.zoom == z && st.view.pan != pan, "without Ctrl it pans");
        // The sensitivity scales it.
        let (mut slow, mut b2) = view(LevelKind::Raster, Tool::Brush);
        slow.prefs.zoom_speed = 0.25;
        b2.middle(&mut slow, Editor::Viewport, at, &right, CTRL);
        assert!(slow.view.zoom > z0 && slow.view.zoom < z1, "{}", slow.view.zoom);

        // Graph editor: sideways the frames only, up and down the values only.
        let mut st = demo();
        let mut b = Bench::new();
        b.frame(&mut st, Editor::Graph, vec![]);
        let g = egui::pos2(700.0, 400.0);
        let (c0, s0) = st.curves.view();
        b.middle(&mut st, Editor::Graph, g, &right, CTRL);
        let (_, s1) = st.curves.view();
        assert!(s1.0 > s0.0 * 1.3 && (s1.1 - s0.1).abs() < 1e-6, "frames zoom: {s0:?} → {s1:?}");
        b.middle(&mut st, Editor::Graph, g, &up, CTRL);
        let (_, s2) = st.curves.view();
        assert!(s2.1 > s1.1 * 1.3 && (s2.0 - s1.0).abs() < 1e-6, "values zoom: {s1:?} → {s2:?}");
        st.prefs.graph_zoom = [1.0, 0.2];
        b.middle(&mut st, Editor::Graph, g, &up, CTRL);
        let (_, s3) = st.curves.view();
        assert!(s3.1 / s2.1 < s2.1 / s1.1, "the value speed is its own");
        let (c, s) = st.curves.view();
        b.middle(&mut st, Editor::Graph, g, &right, Modifiers::NONE);
        assert!(st.curves.view().1 == s && st.curves.view().0 != c, "without Ctrl it pans");
        assert!(c0 != c, "zooming keeps the start point in place, so the centre moves");

        // Compositor.
        let mut b = Bench::new();
        b.frame(&mut st, Editor::Nodes, vec![]);
        let n = egui::pos2(600.0, 400.0);
        let (_, nz0) = st.nodes.view();
        b.middle(&mut st, Editor::Nodes, n, &right, CTRL);
        let (np, nz1) = st.nodes.view();
        assert!(nz1 > nz0 * 1.2, "{nz0} → {nz1}");
        b.middle(&mut st, Editor::Nodes, n, &right, Modifiers::NONE);
        assert!(st.nodes.view().1 == nz1 && st.nodes.view().0 != np, "without Ctrl it pans");

        // Timeline: the middle button pans, with Ctrl it zooms, and nothing else moves.
        for mods in [Modifiers::NONE, CTRL] {
            let mut st = demo();
            let mut b = Bench::new();
            for _ in 0..3 { b.frame(&mut st, Editor::Timeline, vec![]) }
            let (frame, cells) = (st.frame, st.project.columns.iter().map(|c| c.cells.clone()).collect::<Vec<_>>());
            b.middle(&mut st, Editor::Timeline, egui::pos2(700.0, 120.0), &[egui::vec2(-40.0, 0.0); 6], mods);
            assert_eq!(st.frame, frame, "{mods:?}");
            assert!(st.project.columns.iter().map(|c| c.cells.clone()).collect::<Vec<_>>() == cells);
            assert!(st.sheet.panning_now().is_none(), "the pan ends with the button");
            assert_eq!(st.sheet.cell_w < 16.0, mods.ctrl, "only Ctrl zooms, and left zooms out: {}", st.sheet.cell_w);
        }
    }

    #[test]
    fn ctrl_middle_drag_zooms_the_timeline_about_the_pointer() {
        let mut st = demo();
        let mut b = Bench::new();
        for _ in 0..3 { b.frame(&mut st, Editor::Timeline, vec![]) }
        // The frame whose number is at this x, by clicking on it.
        let under = |b: &mut Bench, st: &mut Studio, x: f32| {
            let q = egui::pos2(x, 10.0);
            b.frame(st, Editor::Timeline, vec![egui::Event::PointerMoved(q)]);
            for pressed in [true, false] { b.frame(st, Editor::Timeline, vec![egui::Event::PointerButton { pos: q, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]) }
            st.frame as i32
        };
        let (x, far) = (700.0, 1000.0);
        let (f0, g0) = (under(&mut b, &mut st, x), under(&mut b, &mut st, far));
        assert!(f0 > 5 && g0 > f0, "{f0} {g0}");
        // In: the frame under the pointer stays there, the others spread.
        let cells = st.project.columns.iter().map(|c| c.cells.clone()).collect::<Vec<_>>();
        b.middle(&mut st, Editor::Timeline, egui::pos2(x, 90.0), &[egui::vec2(10.0, 0.0); 12], CTRL);
        let w1 = st.sheet.cell_w;
        assert!(w1 > 16.0 * 1.6, "{w1}");
        let (f1, g1) = (under(&mut b, &mut st, x), under(&mut b, &mut st, far));
        assert!((f1 - f0).abs() <= 1 && g1 < g0, "{f0} → {f1}, {g0} → {g1}");
        // Out again, downwards, from the numbers.
        b.middle(&mut st, Editor::Timeline, egui::pos2(x, 10.0), &[egui::vec2(0.0, 10.0); 12], CTRL);
        assert!((st.sheet.cell_w - 16.0).abs() < 0.1, "{}", st.sheet.cell_w);
        assert!((under(&mut b, &mut st, x) - f0).abs() <= 1);
        // Far along the sheet, and down to the smallest frames: still in place, never past the limits.
        for _ in 0..4 { b.middle(&mut st, Editor::Timeline, egui::pos2(x, 90.0), &[egui::vec2(-60.0, 0.0); 9], Modifiers::NONE) }
        let f2 = under(&mut b, &mut st, x);
        assert!(f2 > f0 + 50, "{f2}");
        b.middle(&mut st, Editor::Timeline, egui::pos2(x, 90.0), &[egui::vec2(-30.0, 0.0); 12], CTRL);
        assert_eq!(st.sheet.cell_w, crate::timeline::MIN_CELL);
        assert!((under(&mut b, &mut st, x) - f2).abs() <= 1);
        b.middle(&mut st, Editor::Timeline, egui::pos2(x, 90.0), &[egui::vec2(60.0, 0.0); 12], CTRL);
        assert_eq!(st.sheet.cell_w, 96.0);
        assert!((under(&mut b, &mut st, x) - f2).abs() <= 1);
        // Without Ctrl it pans as before.
        b.middle(&mut st, Editor::Timeline, egui::pos2(x, 90.0), &[egui::vec2(20.0, 0.0); 6], Modifiers::NONE);
        assert_eq!(st.sheet.cell_w, 96.0);
        assert!(st.project.columns.iter().map(|c| c.cells.clone()).collect::<Vec<_>>() == cells, "no cell moves");
    }

    #[test]
    fn zoom_speeds_are_kept_and_repaired() {
        let mut p = Prefs::default();
        assert_eq!((p.zoom_speed, p.graph_zoom), (1.0, [1.0, 1.0]));
        (p.zoom_speed, p.graph_zoom) = (1.5, [0.5, 2.0]);
        let q: Prefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!((q.zoom_speed, q.graph_zoom), (1.5, [0.5, 2.0]));
        // Older preference files have none; broken ones are brought back in range.
        let old: Prefs = serde_json::from_str("{}").unwrap();
        assert_eq!((old.zoom_speed, old.graph_zoom), (1.0, [1.0, 1.0]));
        let bad = Prefs { zoom_speed: 0.0, graph_zoom: [f32::NAN, 99.0], timeline_pan: -3.0, ..Prefs::default() }.sane();
        assert_eq!((bad.zoom_speed, bad.graph_zoom, bad.timeline_pan), (0.1, [1.0, 4.0], 0.1));
        let mut p = Prefs::default();
        assert_eq!(p.timeline_pan, 1.0);
        p.timeline_pan = 2.5;
        let q: Prefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(q.timeline_pan, 2.5);
    }

    #[test]
    fn a_one_frame_timeline_pans_far_and_at_its_own_speed() {
        // How far the sheet has grown after the same middle drag, at a given pan speed.
        let reach = |speed: f32| {
            let mut st = Studio::new();
            st.prefs.timeline_pan = speed;
            assert_eq!(st.project.len(), 1);
            let mut b = Bench::new();
            for _ in 0..3 { b.frame(&mut st, Editor::Timeline, vec![]) }
            for _ in 0..3 { b.middle(&mut st, Editor::Timeline, egui::pos2(1000.0, 200.0), &[egui::vec2(-100.0, 0.0); 9], Modifiers::NONE) }
            for _ in 0..3 { b.frame(&mut st, Editor::Timeline, vec![]) }
            (st.sheet.reach(), st.frame)
        };
        let (still, _) = reach(0.1);
        let (far, frame) = reach(1.0);
        assert!(far > crate::timeline::ROOM && far > still, "the sheet grows ahead of the view: {still} {far}");
        assert_eq!(frame, 0, "panning never moves the playhead");
    }

    /// A small animated scene exercising every feature.
    fn demo() -> Studio {
        let mut st = Studio::new();
        (st.project.width, st.project.height) = (960, 540);
        let names = ["HB Pencil", "G-Pen", "Watercolor Wash", "Willow Charcoal", "Oil Bristle", "Splatter", "Soft Airbrush"];
        for f in 0..4 {
            st.project.new_drawing(0, f * 2);
            let r = st.project.drawing_mut(0, f * 2).unwrap().edit_raster().unwrap();
            for (i, n) in names.iter().enumerate() {
                let b = st.brushes.iter().find(|b| b.name == *n).unwrap();
                let c = [[40, 40, 60, 255], [190, 40, 40, 255], [60, 120, 200, 255], [30, 30, 30, 255], [220, 150, 40, 255], [80, 150, 70, 255], [140, 70, 170, 255]][i];
                let mut s = crate::brush_engine::Stroke::new(b, c, 960, 540, &r.px.full());
                for k in 0..=60 {
                    let t = k as f32 / 60.0;
                    let y = 60.0 + 70.0 * i as f32 + 18.0 * (t * 7.0 + f as f32).sin();
                    s.add(r.px.edit(), 100.0 + 760.0 * t, y, (t * 3.14).sin(), 0.016);
                }
                s.finish(r.px.edit(), 860.0, 60.0 + 70.0 * i as f32);
            }
        }
        st.project.columns[0].add_loop(0, 5);
        st.project.columns[0].onion = true;
        let c = st.project.add_column(LevelKind::Vector);
        let v = st.project.ensure_drawing(c, 0, false).unwrap().edit_vector().unwrap();
        let pts = (0..=40).map(|i| { let a = i as f32 / 40.0 * 6.2832; [a.cos() * 90.0, a.sin() * 90.0, 8.0] }).collect::<Vec<_>>();
        v.strokes.push(VStroke { fill: true, ..VStroke::line(pts.clone(), 4) });
        v.strokes.push(VStroke::line(pts, 2));
        let peg = st.project.add_object("Peg1".into(), ObjKind::Peg);
        st.select_column(c);
        let obj = st.obj;
        let o = st.project.object_mut(obj).unwrap();
        o.parent = Some(peg);
        for (f, x, y) in [(0.0, -250.0, 60.0), (10.0, 0.0, -120.0), (22.0, 260.0, 80.0)] {
            o.channels[POS_X].set_key(f, x);
            o.channels[POS_Y].set_key(f, y);
        }
        let mods = crate::modifiers::ModKind::defaults();
        o.channels[POS_Y].modifiers.push(crate::modifiers::Modifier::new(mods[0].clone()));
        o.channels[POS_X].modifiers.push(crate::modifiers::Modifier::new(mods[4].clone()));
        let g = &mut st.project.graph;
        for k in [crate::node_fx::Kind::Outline, crate::node_fx::Kind::Shadow] { g.add_fx(obj, k); }
        g.set_blend(obj, 1);
        if let Some(n) = g.nodes.iter_mut().find(|n| n.kind == crate::node_fx::Kind::Shadow) { n.preview = true }
        st
    }
    /// `cargo test write_demo -- --ignored` writes demo.t2rs for manual checks.
    /// Timings of the hot paths, for optimisation passes: `cargo test --release timings -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn timings() {
        use web_time::Instant;
        let ms = |t: Instant, n: usize| t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        // Idle frames of each page, on a scene with several layers.
        let mut d = Desk::new();
        d.st = demo();
        for k in [LevelKind::Vector, LevelKind::Toonz] { d.st.add_layer(k); for f in 0..8 { d.st.project.new_drawing(d.st.col, f); } }
        d.st.view.onion = true;
        for e in [Editor::Viewport, Editor::Timeline, Editor::Graph, Editor::Xsheet, Editor::Nodes] {
            d.ws.focus(e, &mut d.st);
            for _ in 0..5 { d.run(vec![]) }
            let t = Instant::now();
            for i in 0..60 { d.run(vec![egui::Event::PointerMoved(egui::pos2(300.0 + i as f32, 400.0))]) }
            eprintln!("idle frame {e:?}: {:.2} ms", ms(t, 60));
        }
        // A brush stroke, frame by frame.
        for k in [LevelKind::Raster, LevelKind::Toonz, LevelKind::Vector] {
            let (mut st, mut b) = view(k, Tool::Brush);
            (st.project.width, st.project.height) = (1920, 1080);
            st.project.remove_column(0);
            st.add_layer(k);
            let t = Instant::now();
            b.go(&mut st, (-300.0, -100.0), (300.0, 100.0));
            eprintln!("brush stroke {k:?}: {:.1} ms", ms(t, 1));
        }
        // Bucket fills and compositing.
        let mut r = crate::model::Raster::new(1920, 1080);
        for y in 0..1080 { let i = (y * 1920 + 960) * 4; r.px.edit()[i..i + 4].copy_from_slice(&[0, 0, 0, 255]) }
        let t = Instant::now();
        for _ in 0..5 { crate::raster_tools::flood_over(&mut r, 10, 10, [200, 0, 0, 255], 32, 0, None) }
        eprintln!("raster fill 1080p: {:.1} ms", ms(t, 5));
        let mut c = crate::raster_tools::Cm::new(1920, 1080);
        let t = Instant::now();
        for i in 0..5 { c.fill_over(10, 10, 1 + i % 2, 0, crate::raster_tools::Target::Areas, None); }
        eprintln!("toon fill 1080p: {:.1} ms", ms(t, 5));
        let pal = d.st.project.palette.clone();
        let t = Instant::now();
        for _ in 0..10 { let _ = c.pixmap(&pal); }
        eprintln!("toon colouring 1080p: {:.1} ms", ms(t, 10));
        let p = d.st.project.clone();
        let t = Instant::now();
        for f in 0..8 { let _ = crate::render::render_frame(&p, f, 1.0, true); }
        eprintln!("composite frame: {:.1} ms", ms(t, 8));
        for (i, c) in p.columns.iter().enumerate() {
            let t = Instant::now();
            for f in 0..8 { crate::render::with_ctx(&p, f, 1.0, |x| { let _ = (x.layer)(c.obj); }); }
            eprintln!("  layer {i} {:?}: {:.1} ms", p.drawing(i, 0).map(|d| match d { Drawing::Raster(_) => "raster", Drawing::Vector(_) => "vector", Drawing::Toonz(_) => "toonz" }), ms(t, 8));
        }
        eprintln!("  graph nodes: {}", p.graph.nodes.len());
    }
    #[test]
    fn a_zoomed_out_canvas_shows_an_averaged_copy_kept_in_step_with_the_pen() {
        let (mut st, mut b) = view(LevelKind::Raster, Tool::Brush);
        let s = smooth(&st);
        st.pick_brush(s);
        b.go(&mut st, (-100.0, 0.0), (100.0, 0.0));
        // A quarter of the size on screen: the 1/4 copy, 200 × 100.
        st.view.zoom = 0.25;
        b.frame(&mut st, Editor::Viewport, vec![]);
        assert!(st.view.tex.sizes().contains(&[200, 100]), "{:?}", st.view.tex.sizes());
        // Drawn on at that zoom: the copy follows the stroke as it goes.
        let before = inked(&st);
        b.go(&mut st, (-100.0, 40.0), (100.0, 40.0));
        assert!(inked(&st) > before);
        assert!(st.view.tex.sizes().contains(&[200, 100]));
        // At 1:1 and closer, the full-size texture.
        st.view.zoom = 1.5;
        b.frame(&mut st, Editor::Viewport, vec![]);
        assert!(st.view.tex.sizes().contains(&[800, 400]));
    }
    /// A quick circle: few samples, far apart. How far the drawn line strays from the circle
    /// between samples (facets), per layer kind: (largest deviation, mean deviation) in pixels.
    fn fast_circle(kind: LevelKind) -> (f32, f32) {
        let (mut st, mut b) = view(kind, Tool::Brush);
        let s = smooth(&st);
        st.pick_brush(s);
        st.brushes[s].size = 4.0;
        st.opt.size = 4.0;
        let r = 150.0;
        let p = |i: usize| { let a = i as f32 / 14.0 * std::f32::consts::TAU; at(r * a.cos(), r * a.sin()) };
        let e = |q: (f32, f32)| egui::pos2(q.0, q.1);
        let t = Editor::Viewport;
        b.frame(&mut st, t, vec![egui::Event::PointerMoved(e(p(0)))]);
        b.frame(&mut st, t, vec![egui::Event::PointerButton { pos: e(p(0)), button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        for i in 1..=16 { b.frame(&mut st, t, vec![egui::Event::PointerMoved(e(p(i)))]) }
        b.frame(&mut st, t, vec![egui::Event::PointerButton { pos: e(p(16)), button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
        b.frame(&mut st, t, vec![]);
        // The line's radius in many directions, away from where it starts and ends.
        let ink = |x: f32, y: f32| -> bool {
            let (x, y) = ((x + 400.0) as u32, (y + 200.0) as u32);
            match st.project.drawing(0, 0) {
                Some(Drawing::Raster(r)) => r.px[((y * r.w + x) * 4 + 3) as usize] > 100,
                Some(Drawing::Toonz(c)) => crate::raster_tools::unpack(c.px[(y * c.w + x) as usize]).2 < 128,
                Some(Drawing::Vector(v)) => v.strokes.iter().any(|s| crate::vector_tools::hits(s, x as f32 - 400.0, y as f32 - 200.0, 0.0)),
                None => false,
            }
        };
        let mut dev: Vec<f32> = vec![];
        for k in 0..360 {
            let a = (40.0 + k as f32 * 0.8_f32).to_radians();
            let hits: Vec<f32> = (100..200).map(|d| d as f32).filter(|d| ink(d * a.cos(), d * a.sin())).collect();
            if hits.is_empty() { dev.push(99.0); continue }
            let mid = (hits[0] + hits[hits.len() - 1]) / 2.0;
            dev.push(mid);
        }
        let mean = dev.iter().sum::<f32>() / dev.len() as f32;
        (dev.iter().map(|d| (d - mean).abs()).fold(0.0, f32::max), dev.iter().map(|d| (d - mean).abs()).sum::<f32>() / dev.len() as f32)
    }
    #[test]
    #[ignore]
    fn write_demo() { io::save(&demo().project, std::path::Path::new("target/demo.t2rs")).unwrap() }
}

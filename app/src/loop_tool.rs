//! Xsheet columns and non-destructive frame loops.
//!
//! A column stores cells; loops are a separate list. The exposed timeline is computed from
//! both, so repetitions exist without any cell or drawing being written.
use crate::model::{Level, Project};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Cell values: `None` holds the previous drawing, `Some(STOP)` ends the hold.
pub const STOP: u32 = 0;
/// Most passes a loop can make.
pub const MAX_ITERATIONS: u32 = 999;

/// Source range in *stored* cell indices, inclusive.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Loop { pub start: usize, pub end: usize, pub iterations: u32, pub ping_pong: bool,
    /// Frames left out at the end of the last pass, so a loop can stop part way through it.
    #[serde(default)]
    pub cut: usize,
}

impl Loop {
    pub fn len(&self) -> usize { self.end - self.start + 1 }
    /// Number of generated frames (the original pass is excluded).
    pub fn virtual_len(&self) -> usize { (self.len() * self.iterations.saturating_sub(1) as usize).saturating_sub(self.cut) }
    /// Generate exactly `v` frames after the original pass, the last pass possibly partial.
    pub fn set_repeat(&mut self, v: usize) {
        let n = self.len();
        let v = v.min(n * (MAX_ITERATIONS as usize - 1));
        let passes = v.div_ceil(n);
        self.iterations = passes as u32 + 1;
        self.cut = passes * n - v;
    }
    /// Whole passes and extra frames, for labels: "3x", or "2x+1" when the last pass is partial.
    pub fn label(&self) -> String {
        let (n, v) = (self.len(), self.virtual_len());
        let (full, rest) = (v / n + 1, v % n);
        if rest == 0 { format!("{full}x") } else { format!("{full}x+{rest}") }
    }
    /// Stored cell shown by the v-th generated frame.
    pub fn source(&self, v: usize) -> usize {
        let n = self.len();
        let (pass, i) = (v / n + 1, v % n);
        self.start + if self.ping_pong && pass % 2 == 1 { n - 1 - i } else { i }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Slot { Stored(usize), Virtual { lp: usize, src: usize } }
impl Slot {
    pub fn stored(self) -> usize { match self { Slot::Stored(i) => i, Slot::Virtual { src, .. } => src } }
    pub fn is_virtual(self) -> bool { matches!(self, Slot::Virtual { .. }) }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub obj: u32,
    pub level: u32,
    pub cells: Vec<Option<u32>>,
    pub loops: Vec<Loop>,
    pub visible: bool,
    pub locked: bool,
    #[serde(default)]
    pub onion: bool,
    /// A video filling the whole layer, which then holds no drawing.
    #[serde(default)]
    pub clip: Option<crate::media::Clip>,
    /// Group the layer is in.
    #[serde(default)]
    pub group: Option<u32>,
}

impl Column {
    /// Map an exposed frame to the cell that feeds it.
    pub fn slot(&self, frame: usize) -> Slot {
        let mut shift = 0;
        for (i, l) in self.loops.iter().enumerate() {
            let first_virtual = l.end + 1 + shift;
            if frame < first_virtual { break }
            if frame < first_virtual + l.virtual_len() {
                return Slot::Virtual { lp: i, src: l.source(frame - first_virtual) };
            }
            shift += l.virtual_len();
        }
        Slot::Stored(frame - shift)
    }
    /// The loop an exposed frame is in: the frames it repeats, or their repetitions.
    pub fn loop_at(&self, frame: usize) -> Option<usize> {
        match self.slot(frame) {
            Slot::Virtual { lp, .. } => Some(lp),
            Slot::Stored(i) => self.loops.iter().position(|l| (l.start..=l.end).contains(&i)),
        }
    }
    fn hold(&self, stored: usize, through_loops: bool) -> Option<u32> {
        let mut i = stored;
        loop {
            match self.cells.get(i).copied().flatten() {
                Some(STOP) => return None,
                Some(n) => return Some(n),
                None if i == 0 => return None,
                None => i -= 1,
            }
            // A hold that follows a loop continues its last repetition.
            if through_loops {
                if let Some(l) = self.loops.iter().find(|l| l.end == i && l.virtual_len() > 0) {
                    return self.hold(l.source(l.virtual_len() - 1), false);
                }
            }
        }
    }
    /// Drawing exposed at a frame, holds and loops resolved.
    pub fn cell(&self, frame: usize) -> Option<u32> {
        match self.slot(frame) {
            Slot::Stored(i) => self.hold(i, true),
            Slot::Virtual { src, .. } => self.hold(src, false),
        }
    }
    /// Raw cell (None on held frames).
    pub fn raw(&self, frame: usize) -> Option<u32> { self.cells.get(self.slot(frame).stored()).copied().flatten() }
    /// Exposed frame of a stored cell.
    pub fn exposed(&self, stored: usize) -> usize {
        stored + self.loops.iter().filter(|l| l.end < stored).map(|l| l.virtual_len()).sum::<usize>()
    }
    pub fn len(&self) -> usize {
        self.cells.len().max(self.loops.last().map_or(0, |l| l.end + 1))
            + self.loops.iter().map(|l| l.virtual_len()).sum::<usize>()
    }
    pub fn set(&mut self, stored: usize, v: Option<u32>) {
        if self.cells.len() <= stored {
            if v.is_none() { return }
            self.cells.resize(stored + 1, None);
        }
        self.cells[stored] = v;
        self.trim();
    }
    fn trim(&mut self) { while matches!(self.cells.last(), Some(None)) { self.cells.pop(); } }

    pub fn insert_cells(&mut self, at: usize, cells: Vec<Option<u32>>) {
        let n = cells.len();
        if self.cells.len() < at { self.cells.resize(at, None) }
        self.cells.splice(at..at, cells);
        for l in &mut self.loops {
            if l.start >= at { l.start += n; l.end += n } else if l.end >= at { l.end += n }
        }
        self.trim();
    }
    pub fn remove_cells(&mut self, a: usize, b: usize) {
        if a < self.cells.len() { self.cells.drain(a..(b + 1).min(self.cells.len())); }
        self.loops.retain(|l| !(a <= l.start && b >= l.end));
        let map = |x: usize| if x < a { x } else if x > b { x - (b - a + 1) } else { a };
        for l in &mut self.loops {
            let end_cut = (a..=b).contains(&l.end);
            l.start = map(l.start);
            l.end = if end_cut { a.saturating_sub(1).max(l.start) } else { map(l.end) };
        }
        self.trim();
    }
    /// Change a loop's source range, refusing overlap with its neighbours.
    pub fn set_loop_range(&mut self, i: usize, start: usize, end: usize) -> bool {
        let lo = if i > 0 { self.loops[i - 1].end + 1 } else { 0 };
        let hi = self.loops.get(i + 1).map_or(usize::MAX, |l| l.start - 1);
        if start < lo || end > hi || start > end { return false }
        self.loops[i].start = start;
        self.loops[i].end = end;
        let l = &mut self.loops[i];
        l.cut = l.cut.min(l.len() - 1);
        true
    }
    pub fn add_loop(&mut self, start: usize, end: usize) -> Option<usize> {
        if start > end || self.loops.iter().any(|l| start <= l.end && end >= l.start) { return None }
        let i = self.loops.partition_point(|l| l.start < start);
        self.loops.insert(i, Loop { start, end, iterations: 3, ping_pong: false, cut: 0 });
        Some(i)
    }
    /// Bake one loop: each repetition gets its own copies of the drawings it shows.
    pub fn bake_loop(&mut self, level: &mut Level, lp: usize) {
        if lp >= self.loops.len() { return }
        let l = self.loops[lp].clone();
        let mut baked = vec![];
        let mut last = None;
        // One set of copies per pass: each repetition gets drawings of its own.
        let mut copies: BTreeMap<u32, u32> = BTreeMap::new();
        for v in 0..l.virtual_len() {
            if v % l.len() == 0 { copies.clear() }
            let n = match self.hold(l.source(v), false) {
                None => STOP,
                Some(n) => *copies.entry(n).or_insert_with(|| level.duplicate(n).unwrap_or(STOP)),
            };
            // Keep holds as holds instead of repeating the number.
            baked.push(if last == Some(n) { None } else { Some(n) });
            last = Some(n);
        }
        self.loops.remove(lp);
        self.insert_cells(l.end + 1, baked);
    }
}

impl Project {
    pub fn apply_loop(&mut self, col: usize, lp: usize) {
        if let Some(c) = self.columns.get_mut(col) {
            if let Some(level) = self.levels.get_mut(&c.level) { c.bake_loop(level, lp) }
        }
    }
}

/// Give every loop of `group` the iterations (whole passes), the number of repeated frames or the
/// mode that changed.
pub fn share(p: &mut Project, group: &[(usize, usize)], iterations: Option<u32>, repeat: Option<usize>, ping_pong: Option<bool>) {
    for &(c, l) in group {
        let Some(g) = p.columns.get_mut(c).and_then(|c| c.loops.get_mut(l)) else { continue };
        if let Some(n) = iterations { (g.iterations, g.cut) = (n, 0) }
        if let Some(v) = repeat { g.set_repeat(v) }
        if let Some(m) = ping_pong { g.ping_pong = m }
    }
}

/// The loop at a glance: the frames looped, then each repetition, with their frame numbers.
fn strip(ui: &mut eframe::egui::Ui, l: &Loop, first: usize) {
    use crate::theme;
    use eframe::egui::{pos2, vec2, Align2, FontId, Rect, Sense};
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let (n, total) = (l.len(), l.len() + l.virtual_len());
    let bar = Rect::from_min_size(r.min, vec2(r.width(), 14.0));
    let x = |f: usize| bar.min.x + bar.width() * f as f32 / total as f32;
    let p = ui.painter_at(r);
    p.rect_filled(bar, 5.0, theme::sunk());
    let (mut f, mut pass) = (0, 0);
    // Too many passes to tell apart: one block for all of them.
    let step = if (total / n) as f32 > bar.width() / 4.0 { total } else { n };
    while f < total {
        let e = if pass == 0 { n } else { (f + step).min(total) };
        let c = if pass == 0 { theme::accent() } else { theme::accent().gamma_multiply(if l.ping_pong && pass % 2 == 1 { 0.3 } else { 0.45 }) };
        p.rect_filled(Rect::from_min_max(pos2(x(f), bar.min.y), pos2((x(e) - 1.5).max(x(f) + 1.0), bar.max.y)), 4.0, c);
        (f, pass) = (e, pass + 1);
    }
    let font = FontId::proportional(11.0);
    p.text(pos2(r.min.x, r.max.y), Align2::LEFT_BOTTOM, format!("Frames {} to {}", first + 1, first + n), font.clone(), theme::soft());
    p.text(r.max, Align2::RIGHT_BOTTOM, format!("repeated until {}", first + total), font, theme::dim());
}
/// Body of the Loop panel, for the loops in `group` (column, loop): the first is shown,
/// and its iterations, mode and length are given to the others, made with it on other layers.
/// Returns false when the panel must close.
pub fn settings_ui(ui: &mut eframe::egui::Ui, p: &mut Project, group: &[(usize, usize)]) -> bool {
    use eframe::egui::{self, DragValue};
    let valid = |p: &Project, (c, l): (usize, usize)| p.columns.get(c).is_some_and(|c| l < c.loops.len());
    let group: Vec<(usize, usize)> = group.iter().copied().filter(|g| valid(p, *g)).collect();
    let Some(&(col, lp)) = group.first() else { return false };
    let linked = group.len() > 1;
    let c = &mut p.columns[col];
    let before = c.loops[lp].clone();
    let mut l = before.clone();
    let shown = c.exposed(l.start);
    use crate::{icon_data as ic, icons, widgets};
    ui.set_width(264.0);
    ui.spacing_mut().item_spacing.y = 7.0;
    if linked { ui.weak(format!("Linked: made together on {} layers", group.len())); }
    strip(ui, &l, shown);
    let mut repeat = l.virtual_len();
    // Values sit at the right, so each row is laid out from its end.
    let num = egui::vec2(52.0, 24.0);
    widgets::row(ui, "Times played", None, |ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        if icons::btn(ui, &ic::ADD, "Once more").clicked() { l.iterations = (l.iterations + 1).min(MAX_ITERATIONS) }
        ui.add_sized(num, DragValue::new(&mut l.iterations).range(1..=MAX_ITERATIONS));
        if icons::btn(ui, &ic::REMOVE, "Once less").clicked() { l.iterations = (l.iterations - 1).max(1) }
    });
    widgets::row(ui, "Repeated frames", None, |ui| ui.add_sized(num, DragValue::new(&mut repeat).range(0..=l.len() * (MAX_ITERATIONS as usize - 1))).on_hover_text("Frames after the first pass. The last pass can stop part way."));
    // Each layer keeps its own range: it is edited one loop at a time.
    if !linked {
        let (mut a, mut b) = (shown + 1, shown + l.len());
        widgets::row(ui, "Frames looped", None, |ui| {
            ui.add_sized(num, DragValue::new(&mut b).range(a..=99999)).on_hover_text("Last frame of the loop");
            ui.weak("to");
            ui.add_sized(num, DragValue::new(&mut a).range(1..=b)).on_hover_text("First frame of the loop");
        });
        let base = shown - l.start;
        if a > base { c.set_loop_range(lp, a - 1 - base, b - 1 - base); }
    }
    widgets::row(ui, "Direction", None, |ui| {
        let (mut a, mut b) = (!l.ping_pong, l.ping_pong);
        if icons::toggle_labeled(ui, &mut b, &ic::ARROW_LEFTRIGHT, "Ping-pong").clicked() { l.ping_pong = true }
        if icons::toggle_labeled(ui, &mut a, &ic::FILE_REFRESH, "Cycle").clicked() { l.ping_pong = false }
    });
    let iterations = (l.iterations != before.iterations).then_some(l.iterations);
    let length = (iterations.is_none() && repeat != before.virtual_len()).then_some(repeat);
    let mode = (l.ping_pong != before.ping_pong).then_some(l.ping_pong);
    share(p, &group, iterations, length, mode);
    ui.separator();
    let mut open = true;
    // Last loops first, so removing one does not move the others of the same layer.
    let mut desc = group.clone();
    desc.sort_by(|a, b| b.cmp(a));
    ui.horizontal(|ui| {
        if icons::labeled(ui, &ic::CHECKMARK, "Apply Loop").on_hover_text("Turn the repetitions into drawings of their own").clicked() {
            for &(c, l) in &desc { p.apply_loop(c, l) }
            open = false;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| if icons::labeled(ui, &ic::TRASH, "Remove").on_hover_text("Take the loop away, and keep the frames it looped").clicked() {
            for &(c, l) in &desc { p.columns[c].loops.remove(l); }
            open = false;
        });
    });
    open
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> Project {
        let mut p = Project::new();
        p.width = 4;
        p.height = 4;
        for f in 0..5 { p.new_drawing(0, f); }
        p
    }
    fn exposure(p: &Project) -> Vec<u32> { (0..p.columns[0].len()).map(|f| p.columns[0].cell(f).unwrap_or(0)).collect() }
    #[test]
    fn virtual_loop_pushes_later_cells_and_shares_drawings() {
        let mut p = setup();
        p.columns[0].add_loop(1, 2);
        assert_eq!(exposure(&p), [1, 2, 3, 2, 3, 2, 3, 4, 5]);
        assert_eq!(p.levels.values().next().unwrap().drawings.len(), 5);
        assert_eq!(p.drawing(0, 1).unwrap().uid(), p.drawing(0, 3).unwrap().uid());
        p.columns[0].loops[0].ping_pong = true;
        assert_eq!(exposure(&p), [1, 2, 3, 3, 2, 2, 3, 4, 5]);
    }
    #[test]
    fn range_is_editable_afterwards() {
        let mut p = setup();
        p.columns[0].add_loop(1, 2);
        p.columns[0].loops[0].iterations = 2;
        assert!(p.columns[0].set_loop_range(0, 0, 2));
        assert_eq!(exposure(&p), [1, 2, 3, 1, 2, 3, 4, 5]);
        assert!(p.columns[0].add_loop(2, 4).is_none());
        p.columns[0].add_loop(3, 4);
        assert!(!p.columns[0].set_loop_range(0, 0, 3));
        assert_eq!(exposure(&p), [1, 2, 3, 1, 2, 3, 4, 5, 4, 5, 4, 5]);
    }
    #[test]
    fn apply_keeps_exposure_but_makes_independent_drawings() {
        let mut p = setup();
        p.columns[0].add_loop(1, 2);
        let uid = p.drawing(0, 1).unwrap().uid();
        p.apply_loop(0, 0);
        assert_eq!(exposure(&p), [1, 2, 3, 6, 7, 8, 9, 4, 5]);
        assert!(p.columns[0].loops.is_empty());
        assert_eq!(p.drawing(0, 1).unwrap().uid(), uid);
        assert_ne!(p.drawing(0, 3).unwrap().uid(), uid);
    }
    #[test]
    fn holds_inside_and_after_loops() {
        let mut p = setup();
        // 1 - 3 - 5 : two-frame holds
        p.columns[0].cells = vec![Some(1), None, Some(3), None];
        p.columns[0].add_loop(0, 3);
        p.columns[0].loops[0].iterations = 2;
        p.columns[0].loops[0].ping_pong = true;
        let seq = |p: &Project| (0..11).map(|f| p.columns[0].cell(f).unwrap()).collect::<Vec<_>>();
        assert_eq!(seq(&p), [1, 1, 3, 3, 3, 3, 1, 1, 1, 1, 1]);
        p.apply_loop(0, 0);
        assert_eq!(seq(&p), [1, 1, 3, 3, 6, 6, 7, 7, 7, 7, 7]);
    }
    #[test]
    fn stop_frame_ends_hold() {
        let mut p = setup();
        p.columns[0].cells = vec![Some(1), None, Some(STOP), None];
        assert_eq!((p.columns[0].cell(1), p.columns[0].cell(3)), (Some(1), None));
    }
    #[test]
    fn a_loop_can_stop_part_way_through_a_pass() {
        let mut p = setup();
        p.columns[0].add_loop(1, 3);
        p.columns[0].loops[0].set_repeat(4);
        assert_eq!((p.columns[0].loops[0].iterations, p.columns[0].loops[0].cut), (3, 2));
        assert_eq!(p.columns[0].loops[0].label(), "2x+1");
        assert_eq!(exposure(&p), [1, 2, 3, 4, 2, 3, 4, 2, 5]);
        // A hold after the loop continues the frame it stopped on.
        p.columns[0].cells = vec![Some(1), Some(2), Some(3), Some(4), None, Some(5)];
        assert_eq!(exposure(&p), [1, 2, 3, 4, 2, 3, 4, 2, 2, 5]);
        p.columns[0].loops[0].set_repeat(0);
        assert_eq!((p.columns[0].loops[0].virtual_len(), p.columns[0].loops[0].label()), (0, "1x".to_string()));
        p.columns[0].loops[0].set_repeat(5);
        p.apply_loop(0, 0);
        assert_eq!(exposure(&p), [1, 2, 3, 4, 6, 7, 8, 9, 10, 10, 5]);
        // Older scenes have no cut.
        let l: Loop = serde_json::from_str(r#"{"start":0,"end":1,"iterations":2,"ping_pong":false}"#).unwrap();
        assert_eq!(l.cut, 0);
    }
    #[test]
    fn insert_remove_adjust_loops() {
        let mut p = setup();
        p.columns[0].add_loop(2, 3);
        p.columns[0].insert_cells(0, vec![None]);
        assert_eq!((p.columns[0].loops[0].start, p.columns[0].loops[0].end), (3, 4));
        p.columns[0].remove_cells(4, 4);
        assert_eq!((p.columns[0].loops[0].start, p.columns[0].loops[0].end), (3, 3));
        p.columns[0].remove_cells(0, 5);
        assert!(p.columns[0].loops.is_empty());
    }
}

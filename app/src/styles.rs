//! Styles of the layers that draw with them: their colours over time, and moving them between
//! layers. An animated colour is four curves (red, green, blue, opacity) kept with the layer's
//! other curves, so the timeline, the Graph Editor, the scripts and undo treat them like any other.
use crate::app::Studio;
use crate::curve::Channel;
use crate::curve_editor::Owner;
use crate::icon_data as ic;
use crate::icons;
use crate::model::{Level, LevelKind, Project, StageObject};
use eframe::egui::{self, Ui};
use std::borrow::Cow;
use std::collections::BTreeSet;

type Rgba = [u8; 4];
/// Styles a Toon Raster pixel can tell apart.
const MOST: usize = 4094;
const PARTS: [(&str, [u8; 3], f32); 4] = [("Red", [235, 80, 80], 255.0), ("Green", [110, 200, 70], 255.0), ("Blue", [80, 140, 240], 255.0), ("Opacity", [215, 215, 215], 100.0)];
fn value(c: Rgba, k: usize) -> f32 { if k == 3 { c[3] as f32 / 2.55 } else { c[k] as f32 } }
fn byte(v: f32, k: usize) -> u8 { (v * if k == 3 { 2.55 } else { 1.0 }).round().clamp(0.0, 255.0) as u8 }

/// A copied style: its colour, and its curves if it had any.
#[derive(Clone)]
pub struct Copied { color: Rgba, curves: Vec<Channel> }

impl StageObject {
    fn part(&mut self, i: usize, k: usize) -> Option<&mut Channel> { self.channels.iter_mut().find(|c| c.style == Some((i as u16, k as u8))) }
    fn parts(&self, i: usize) -> impl Iterator<Item = &Channel> { self.channels.iter().filter(move |c| c.style.is_some_and(|s| s.0 as usize == i)) }
}

impl Project {
    fn column_object(&self, col: usize) -> Option<&StageObject> { self.object(self.columns.get(col)?.obj) }
    fn column_object_mut(&mut self, col: usize) -> Option<&mut StageObject> { let o = self.columns.get(col)?.obj; self.object_mut(o) }
    fn column_level_mut(&mut self, col: usize) -> Option<&mut Level> { let l = self.columns.get(col)?.level; self.levels.get_mut(&l) }

    /// The styles of a layer as they are at a frame.
    pub fn column_colors(&self, col: usize, frame: usize) -> Cow<'_, [Rgba]> {
        let mut out = Cow::Borrowed(self.column_palette(col));
        let Some(o) = self.column_object(col) else { return out };
        for c in o.channels.iter().filter(|c| c.animated()) {
            let Some((i, k)) = c.style.filter(|s| (s.0 as usize) < out.len()) else { continue };
            out.to_mut()[i as usize][k as usize] = byte(c.eval(frame as f32), k as usize);
        }
        out
    }
    pub fn style_animated(&self, col: usize, i: usize) -> bool { self.column_object(col).is_some_and(|o| o.parts(i).any(|c| c.animated())) }
    pub fn style_keyed(&self, col: usize, i: usize, frame: usize) -> bool { self.column_object(col).is_some_and(|o| o.parts(i).any(|c| c.key_at(frame as f32).is_some())) }

    /// Keep the colour a style has at a frame as a keyframe there.
    pub fn key_style(&mut self, col: usize, i: usize, frame: usize) {
        let Some(c) = self.column_colors(col, frame).get(i).copied() else { return };
        let Some(o) = self.column_object_mut(col) else { return };
        for (k, (name, color, max)) in PARTS.iter().enumerate() {
            if o.part(i, k).is_none() {
                let mut new = Channel::new(&format!("Style {i} {name}"), *color, value(c, k), 0.0, *max);
                new.style = Some((i as u16, k as u8));
                o.channels.push(new);
            }
            if let Some(ch) = o.part(i, k).filter(|c| !c.locked) { ch.set_key(frame as f32, value(c, k)); }
        }
    }
    /// Take a style's keyframe away. Without any left, it keeps the colour it had there.
    pub fn unkey_style(&mut self, col: usize, i: usize, frame: usize) {
        let was = self.column_colors(col, frame).get(i).copied();
        let Some(o) = self.column_object_mut(col) else { return };
        for k in 0..4 { if let Some(c) = o.part(i, k).filter(|c| !c.locked) { c.keys.retain(|k| (k.frame - frame as f32).abs() >= 0.5); c.refresh() } }
        if !self.style_animated(col, i) { self.still_style(col, i, was) }
    }
    /// One colour for the whole shot again: the one a style has at this frame.
    pub fn stop_style(&mut self, col: usize, i: usize, frame: usize) {
        let was = self.column_colors(col, frame).get(i).copied();
        self.still_style(col, i, was);
    }
    fn still_style(&mut self, col: usize, i: usize, c: Option<Rgba>) {
        if let Some(o) = self.column_object_mut(col) { o.channels.retain(|c| c.style.is_none_or(|s| s.0 as usize != i)) }
        if let (Some(c), Some(p)) = (c, self.column_level_mut(col).and_then(|l| l.palette.get_mut(i))) { *p = c }
    }
    /// Give a style a colour: for the whole shot, or at this frame once it is animated (as a
    /// keyframe with automatic keys).
    pub fn paint_style(&mut self, col: usize, i: usize, frame: usize, c: Rgba, key: bool) {
        if self.column_colors(col, frame).get(i).is_none_or(|was| *was == c) { return }
        for k in 0..4 {
            let v = value(c, k);
            if let Some(ch) = self.column_object_mut(col).and_then(|o| o.part(i, k)) {
                if ch.animated() { ch.put(frame as f32, v, key && !ch.keys.is_empty()); continue }
                ch.default = v;
            }
            if let Some(p) = self.column_level_mut(col).and_then(|l| l.palette.get_mut(i)) { p[k] = c[k] }
        }
    }
    /// Forget the curves of a level's styles from the `n`th on, once those styles are gone.
    pub fn drop_style_curves(&mut self, level: u32, n: usize) {
        let objs: Vec<u32> = self.columns.iter().filter(|c| c.level == level).map(|c| c.obj).collect();
        for o in self.objects.iter_mut().filter(|o| objs.contains(&o.id)) { o.channels.retain(|c| c.style.is_none_or(|s| (s.0 as usize) < n)) }
    }
}

impl Studio {
    /// The active layer draws with styles.
    pub fn styled(&self) -> bool { matches!(self.active_kind(), Some(LevelKind::Toonz | LevelKind::Vector)) }
    fn style_level(&self) -> Option<u32> { self.project.columns.get(self.col).map(|c| c.level) }
    /// The styles selected on the active layer; the active one is always among them.
    pub fn picked_styles(&self) -> Vec<usize> {
        let n = self.palette().len();
        match &self.pal.picked {
            (l, v) if Some(*l) == self.style_level() && v.contains(&self.style) => v.iter().copied().filter(|i| *i < n).collect(),
            _ => vec![self.style.min(n.saturating_sub(1))],
        }
    }
    fn pick_styles(&mut self, v: BTreeSet<usize>) { if let Some(l) = self.style_level() { self.pal.picked = (l, v) } }
    /// A click on a style: alone, one more or less (Ctrl), or everything up to it (Shift).
    pub fn click_style(&mut self, i: usize, ctrl: bool, shift: bool) {
        let mut v: BTreeSet<usize> = self.picked_styles().into_iter().collect();
        if shift { v = (self.style.min(i)..=self.style.max(i)).collect() }
        else if !ctrl { v = [i].into(); self.pick_style(i) }
        else if v.len() > 1 && v.remove(&i) { if self.style == i { if let Some(j) = v.last() { self.pick_style(*j) } } }
        else { v.insert(i); self.pick_style(i) }
        self.pick_styles(v);
    }
    pub fn pick_all_styles(&mut self) { self.pick_styles((0..self.palette().len()).collect()) }
    /// Ctrl C and Ctrl V with the pointer on the Color panel. True when they are for it.
    pub fn style_clipboard(&mut self, ctx: &egui::Context) -> bool {
        if !std::mem::take(&mut self.pal.hover) || !self.styled() || ctx.wants_keyboard_input() || self.modal() { return false }
        let (c, v) = ctx.input(|i| (i.events.iter().any(|e| matches!(e, egui::Event::Copy)), i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)))));
        if c { let l = self.picked_styles(); self.copy_styles(ctx, &l) }
        if v { self.paste_styles() }
        true
    }
    /// Copy styles, with their keyframes. Their colours also go to the system as text.
    pub fn copy_styles(&mut self, ctx: &egui::Context, list: &[usize]) {
        if !self.styled() { return }
        let (now, base) = (self.palette(), self.project.column_palette(self.col).to_vec());
        let o = self.project.column_object(self.col);
        let v: Vec<Copied> = list.iter().filter_map(|i| Some(Copied { color: *base.get(*i)?, curves: o.map_or(vec![], |o| o.parts(*i).cloned().collect()) })).collect();
        if v.is_empty() { return }
        let hex: Vec<String> = list.iter().filter_map(|i| now.get(*i)).map(|c| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])).collect();
        ctx.copy_text(hex.join(" "));
        self.status = format!("{} copied", count(v.len()));
        self.pal.clip = v;
    }
    /// Add the copied styles after the active layer's own, and select them.
    pub fn paste_styles(&mut self) {
        if !self.styled() || self.pal.clip.is_empty() { return }
        let (col, clip) = (self.col, self.pal.clip.clone());
        let Some(p) = self.palette_mut() else { return };
        let n = p.len();
        let clip = &clip[..clip.len().min(MOST.saturating_sub(n))];
        if clip.is_empty() { return }
        p.extend(clip.iter().map(|c| c.color));
        if let Some(o) = self.project.column_object_mut(col) {
            for (j, c) in clip.iter().enumerate() {
                for ch in &c.curves {
                    let Some((_, k)) = ch.style else { continue };
                    let mut ch = ch.clone();
                    ch.name = format!("Style {} {}", n + j, PARTS[k as usize & 3].0);
                    ch.style = Some(((n + j) as u16, k));
                    o.channels.push(ch);
                }
            }
        }
        self.pick_style(n);
        self.pick_styles((n..n + clip.len()).collect());
        self.status = format!("{} pasted", count(clip.len()));
    }
    /// Open the Graph Editor on the curves of a style.
    pub fn show_style_curves(&mut self, i: usize) {
        let Some(id) = self.project.columns.get(self.col).map(|c| c.obj) else { return };
        let Some(o) = self.project.object_mut(id) else { return };
        let mut list = vec![];
        for (n, c) in o.channels.iter_mut().enumerate().filter(|(_, c)| c.style.is_some_and(|s| s.0 as usize == i)) {
            c.visible = true;
            list.push(((Owner::Object(id), n), c.keys.iter().map(|k| k.id).collect::<Vec<_>>()));
        }
        self.obj = id;
        self.curves.focus(&list);
        self.prefs.open(crate::areas::Side::Graph);
        self.prefs.now().folded.retain(|s| *s != crate::areas::Side::Graph);
    }
}
fn count(n: usize) -> String { format!("{n} style{}", if n > 1 { "s" } else { "" }) }

/// The keyframes of a colour, in the menu of a right click on the wheel or on a style.
pub fn key_menu(ui: &mut Ui, st: &mut Studio, list: &[usize]) {
    let (col, f) = (st.col, st.frame);
    if !st.styled() {
        ui.add_enabled_ui(false, |ui| icons::labeled(ui, &ic::KEY_HLT, "New keyframe"));
        ui.weak("Only on Toon Raster and Vector layers");
        return;
    }
    let mut done = false;
    let what = if list.len() > 1 { format!(" on {}", count(list.len())) } else { String::new() };
    if list.iter().any(|i| !st.project.style_keyed(col, *i, f)) {
        if icons::labeled(ui, &ic::KEY_HLT, &format!("New keyframe{what}")).on_hover_text("Keep this colour at this frame").clicked() {
            for i in list { st.project.key_style(col, *i, f) }
            done = true;
        }
    }
    if list.iter().any(|i| st.project.style_keyed(col, *i, f)) && icons::labeled(ui, &ic::KEY_DEHLT, "Remove keyframe").clicked() {
        for i in list { st.project.unkey_style(col, *i, f) }
        st.curves.forget();
        done = true;
    }
    if list.iter().any(|i| st.project.style_animated(col, *i)) {
        if icons::labeled(ui, &ic::TRASH, "Remove all its keyframes").on_hover_text("One colour for the whole shot again: this one").clicked() {
            for i in list { st.project.stop_style(col, *i, f) }
            st.curves.forget();
            done = true;
        }
        if icons::labeled(ui, &ic::GRAPH, "Show in the Graph Editor").clicked() {
            if let Some(i) = list.iter().find(|i| st.project.style_animated(col, **i)) { st.show_style_curves(*i) }
            done = true;
        }
    }
    if done { ui.close_menu() }
}
/// Copy, paste and select styles.
pub fn copy_menu(ui: &mut Ui, st: &mut Studio, list: &[usize]) {
    let n = st.pal.clip.len();
    if !list.is_empty() && icons::labeled(ui, &ic::COPYDOWN, &if list.len() > 1 { format!("Copy {}", count(list.len())) } else { "Copy style".into() }).on_hover_text("Ctrl C, with the pointer on the Color panel").clicked() { st.copy_styles(ui.ctx(), list); ui.close_menu() }
    if ui.add_enabled_ui(n > 0, |ui| icons::labeled(ui, &ic::PASTEDOWN, &if n > 0 { format!("Paste {}", count(n)) } else { "Paste styles".into() })).inner.on_hover_text("Ctrl V, with the pointer on the Color panel. They are added to this layer.").clicked() { st.paste_styles(); ui.close_menu() }
    if st.palette().len() > 1 && icons::labeled(ui, &ic::SELECT_SET, "Select all styles").on_hover_text("Ctrl click adds a style to the selection, Shift click everything up to it").clicked() { st.pick_all_styles(); ui.close_menu() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Drawing, Vector};
    const RED: Rgba = [200, 0, 0, 255];
    const BLUE: Rgba = [0, 0, 200, 255];

    fn studio(k: LevelKind) -> Studio {
        let mut st = Studio::new();
        st.prefs.layer_kind = k;
        st.begin(Project::new());
        (st.project.width, st.project.height) = (32, 32);
        st.set_color(RED);
        st
    }
    /// A layer all in its first style, held for eleven frames.
    fn filled(k: LevelKind) -> Studio {
        let mut st = studio(k);
        for f in 0..11 { st.project.ensure_drawing(0, f, false); }
        match st.project.drawing_mut(0, 0).unwrap() {
            Drawing::Toonz(c) => { let c = std::sync::Arc::make_mut(c); c.px.edit().fill(crate::raster_tools::pack(0, 1, 255)) }
            Drawing::Vector(v) => *v = std::sync::Arc::new(Vector::of(vec![crate::model::VStroke { style: 0, fill: true, pts: vec![[-16.0, -16.0, 1.0], [16.0, -16.0, 1.0], [16.0, 16.0, 1.0], [-16.0, 16.0, 1.0]], holes: vec![], winding: false, nodes: vec![], group: 0 }])),
            _ => unreachable!(),
        }
        st
    }
    fn animated(k: LevelKind) -> Studio {
        let mut st = filled(k);
        st.project.key_style(0, 0, 0);
        st.frame = 10;
        st.set_color(BLUE);
        st.project.key_style(0, 0, 10);
        st
    }

    #[test]
    fn a_keyed_colour_changes_over_time_in_the_picture() {
        for k in [LevelKind::Toonz, LevelKind::Vector] {
            let st = animated(k);
            assert_eq!((st.project.column_colors(0, 0)[0], st.project.column_colors(0, 10)[0]), (RED, BLUE));
            let half = st.project.column_colors(0, 5)[0];
            assert!(half[0].abs_diff(100) < 3 && half[2].abs_diff(100) < 3 && half[3] == 255, "{half:?}");
            // One held drawing, three colours.
            let at = |f| { let p = crate::render::render_frame(&st.project, f, 1.0, false).pixel(16, 16).unwrap(); [p.red(), p.green(), p.blue(), p.alpha()] };
            assert_eq!((at(0), at(5), at(10), at(30)), (RED, half, BLUE, BLUE), "{k:?}");
        }
    }
    #[test]
    fn the_wheel_edits_the_whole_shot_until_there_is_a_key() {
        let mut st = studio(LevelKind::Toonz);
        // Even with automatic keyframes on.
        st.prefs.auto_key = true;
        st.frame = 4;
        st.set_color(BLUE);
        assert!(!st.project.style_animated(0, 0) && st.project.column_colors(0, 0)[0] == BLUE);
        st.project.key_style(0, 0, 4);
        assert!(st.project.style_keyed(0, 0, 4) && !st.project.style_keyed(0, 0, 5));
        assert!(st.project.object(st.obj).unwrap().has_key(4.0), "the timeline shows it");
        st.frame = 8;
        assert!(!st.follow_style());
        st.set_color(RED);
        assert!(st.project.style_keyed(0, 0, 8));
        st.frame = 4;
        assert!(st.follow_style() && st.color == BLUE, "the wheel follows the playhead");
        // Removing them: the last one leaves its colour.
        st.project.unkey_style(0, 0, 4);
        assert_eq!(st.project.column_colors(0, 0)[0], RED);
        st.project.unkey_style(0, 0, 8);
        assert!(!st.project.style_animated(0, 0) && st.project.column_palette(0)[0] == RED);
        assert_eq!(st.project.object(st.obj).unwrap().channels.len(), 10, "no curve left behind");
    }
    #[test]
    fn colour_keys_are_saved_and_older_scenes_still_open() {
        let st = animated(LevelKind::Toonz);
        let t = serde_json::to_string(&st.project).unwrap();
        let p: Project = serde_json::from_str(&t).unwrap();
        for f in [0, 5, 10] { assert_eq!(p.column_colors(0, f), st.project.column_colors(0, f)) }
        let old = serde_json::to_string(&Project::new()).unwrap().replace(",\"style\":null", "");
        assert!(!old.contains("\"style\":null") && serde_json::from_str::<Project>(&old).is_ok());
    }
    #[test]
    fn styles_are_selected_copied_and_pasted_with_their_keys() {
        let ctx = egui::Context::default();
        let mut st = animated(LevelKind::Toonz);
        st.palette_mut().unwrap().extend([[1, 2, 3, 255], [4, 5, 6, 128], [7, 8, 9, 255]]);
        st.click_style(0, false, false);
        st.click_style(2, true, false);
        assert_eq!((st.picked_styles(), st.style), (vec![0, 2], 2));
        st.click_style(2, true, false);
        assert_eq!((st.picked_styles(), st.style), (vec![0], 0));
        st.click_style(0, true, false);
        assert_eq!(st.picked_styles(), [0], "never none");
        st.click_style(2, false, true);
        assert_eq!(st.picked_styles(), [0, 1, 2]);
        st.click_style(1, true, false);
        let l = st.picked_styles();
        assert_eq!(l, [0, 2]);
        st.copy_styles(&ctx, &l);
        // To another layer, of the other kind: after its own style.
        st.add_layer(LevelKind::Vector);
        let to = st.col;
        assert_eq!(st.picked_styles(), [0], "each layer has its own selection");
        st.paste_styles();
        assert_eq!((st.palette().len(), st.picked_styles(), st.style), (3, vec![1, 2], 1));
        for f in [0, 5, 10] { assert_eq!(st.project.column_colors(to, f)[1], st.project.column_colors(1 - to, f)[0], "its keyframes came along") }
        assert_eq!(st.palette()[2], [4, 5, 6, 128]);
        assert!(!st.project.style_animated(to, 2) && !st.project.style_animated(to, 0));
        // Independent from the first ones.
        st.project.stop_style(to, 1, 0);
        assert!(st.project.style_animated(1 - to, 0));
        // Nowhere to go on a Raster layer.
        st.add_layer(LevelKind::Raster);
        let before = st.project.clone();
        st.paste_styles();
        assert!(st.project == before);
    }
}

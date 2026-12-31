//! Properties, outliner, palette, transport bar and export dialog.
use crate::app::Studio;
use crate::widgets::List;
use crate::icon_data as ic;
use crate::model::*;
use crate::raster_tools as rt;
use crate::timeline::{add_fx, blend_combo, channel_row, fx_popover};
use crate::widgets::{self, section};
use crate::{canvas, color_picker, icons, rig, theme};
use eframe::egui::{self, pos2, vec2, Color32, Rect, Sense, Stroke, Ui};

pub fn onion_panel(ui: &mut Ui, st: &mut Studio) {
    let frame = st.frame;
    let v = &mut st.view;
    crate::widgets::check(ui, &mut v.onion, "Show onion skin");
    widgets::row(ui, "Mode", None, |ui| {
        ui.selectable_value(&mut v.onion_exposed, true, "Exposed Frames Only").on_hover_text("Squares on the ruler: each one is a drawing, holds skipped");
        ui.selectable_value(&mut v.onion_exposed, false, "Frames").on_hover_text("Circles on the ruler: each one is a frame");
    });
    onion_graph(ui, v);
    widgets::sub(ui, "Quick range", |ui| {
        for (name, sign) in [("Before", -1), ("After", 1)] {
            let mut n = v.marks.iter().filter(|m| m.signum() == sign).map(|m| m.unsigned_abs() as usize).max().unwrap_or(0);
            if widgets::slider_int(ui, name, &mut n, 0..=canvas::ONION_REACH as usize) { v.onion_range(sign, n as i32) }
        }
        ui.weak("Point under the frame numbers and click to choose frames one by one.");
    });
    widgets::row(ui, "Before tint", None, |ui| color_picker::button(ui, "before", &mut v.tex.tints[0]));
    widgets::row(ui, "After tint", None, |ui| color_picker::button(ui, "after", &mut v.tex.tints[1]));
    ui.horizontal(|ui| {
        if icons::labeled(ui, &ic::PINNED, "Pin this frame").clicked() && !v.onion_fixed.contains(&frame) { v.onion_fixed.push(frame); v.onion = true }
        if !v.onion_fixed.is_empty() && icons::btn(ui, &ic::X, "Unpin all").clicked() { v.onion_fixed.clear() }
    });
}

/// A smooth curve through points sorted by x, flat at both ends, which never goes past them
/// (monotone cubic interpolation).
fn smooth(pts: &[(f32, f32)], x: f32) -> f32 {
    let n = pts.len();
    if n == 0 { return 0.0 }
    let i = pts.partition_point(|p| p.0 <= x);
    if i == 0 { return pts[0].1 }
    if i == n { return pts[n - 1].1 }
    let rise = |i: usize| (pts[i + 1].1 - pts[i].1) / (pts[i + 1].0 - pts[i].0);
    let slope = |i: usize| {
        if i == 0 || i == n - 1 { return 0.0 }
        let (a, b) = (rise(i - 1), rise(i));
        if a * b <= 0.0 { 0.0 } else { 2.0 * a * b / (a + b) }
    };
    let (a, b) = (pts[i - 1], pts[i]);
    let h = b.0 - a.0;
    let t = (x - a.0) / h;
    let (t2, t3) = (t * t, t * t * t);
    (2.0 * t3 - 3.0 * t2 + 1.0) * a.1 + (t3 - 2.0 * t2 + t) * h * slope(i - 1) + (3.0 * t2 - 2.0 * t3) * b.1 + (t3 - t2) * h * slope(i)
}
/// The opacity of each frame of the onion skin, as a curve around the playhead pulled up or down
/// at each frame, whose numbers show or hide them; under it, the opacity of the whole.
pub fn onion_graph(ui: &mut Ui, v: &mut canvas::View) {
    const TOP: f32 = 24.0;
    const TALL: f32 = 72.0;
    const FOOT: f32 = 24.0;
    // As many frames as the width holds, the playhead in the middle.
    let room = ui.available_width();
    let n = (((room / 23.0).floor() as i32 - 1) / 2).clamp(3, canvas::ONION_REACH);
    let w = room / (2 * n + 1) as f32;
    let (r, _) = ui.allocate_exact_size(vec2(room, TOP + TALL + FOOT), Sense::hover());
    let base = ui.id().with("onion level");
    let (font, floor, mid) = (egui::FontId::proportional(10.5), r.min.y + TOP + TALL, r.center().x);
    let high = |o: f32| floor - TALL * o.clamp(0.0, 1.0);
    let slot = |k: i32| Rect::from_min_size(pos2(mid + (k as f32 - 0.5) * w, r.min.y + TOP - 8.0), vec2(w, TALL + 8.0));
    let foot = |k: i32| Rect::from_min_size(pos2(slot(k).min.x, floor), vec2(w, FOOT));
    let mut hot = None;
    for k in (-n..=n).filter(|k| *k != 0) {
        let resp = ui.interact(slot(k), base.with(k), Sense::click_and_drag());
        let down = resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
        if resp.double_clicked() { v.onion_levels.remove(&k); }
        else if let (true, Some(q)) = (down, resp.interact_pointer_pos()) {
            v.onion_levels.insert(k, (((floor - q.y) / TALL).clamp(0.0, 1.0) * 100.0).round() / 100.0);
            v.marks.insert(k);
            v.onion = true;
        }
        if resp.hovered() || down { hot = Some((k, down)) }
        let resp = ui.interact(foot(k), base.with((k, "on")), Sense::click());
        let on = v.marks.contains(&k);
        if resp.clicked() { if on { v.marks.remove(&k); } else { v.marks.insert(k); v.onion = true } }
        let ink = if resp.hovered() { theme::strong() } else if on { theme::soft() } else { theme::off() };
        ui.painter().text(foot(k).center() + vec2(0.0, 2.0), egui::Align2::CENTER_CENTER, k.abs().to_string(), font.clone(), ink);
        resp.on_hover_text(if on { "Hide this frame" } else { "Show this frame" });
    }
    let p = ui.painter_at(r.expand(3.0));
    p.hline(r.x_range(), floor, Stroke::new(1.0_f32, theme::outline()));
    let mut dots = vec![];
    for side in [-1, 1] {
        let ink = if v.onion { theme::rgb(v.tex.tints[(side > 0) as usize]) } else { theme::off() };
        let mut pts = vec![(0.0, high(1.0))];
        let marks: Vec<i32> = (1..=canvas::ONION_REACH).map(|k| k * side).filter(|k| v.marks.contains(k)).collect();
        for (i, k) in marks.iter().enumerate() {
            let level = v.onion_level(*k, i as i32 + 1);
            // Changes ease in, except under the pointer, which the curve follows at once.
            let y = high(ui.ctx().animate_value_with_time(base.with((*k, "ease")), level, if hot == Some((*k, true)) { 0.0 } else { 0.14 }));
            pts.push((k.abs() as f32 * w, y));
            if k.abs() <= n { dots.push((pos2(mid + *k as f32 * w, y), ink, level, hot.is_some_and(|h| h.0 == *k))) }
        }
        if marks.is_empty() { continue }
        // It comes down to nothing right after the last frame shown.
        pts.push(((marks.last().map_or(0, |k| k.abs()) as f32 + 0.9) * w, floor));
        let end = pts[pts.len() - 1].0.min(room / 2.0);
        let steps = (end / 2.0).ceil().max(1.0) as usize;
        let line: Vec<egui::Pos2> = (0..=steps).map(|i| { let x = end * i as f32 / steps as f32; pos2(mid + x * side as f32, smooth(&pts, x)) }).collect();
        let (mut body, flat) = (egui::Mesh::default(), theme::mix(theme::panel(), ink, 0.2));
        for q in &line { body.colored_vertex(*q, flat); body.colored_vertex(pos2(q.x, floor), flat); }
        for i in 0..steps as u32 { let a = i * 2; body.add_triangle(a, a + 1, a + 2); body.add_triangle(a + 1, a + 3, a + 2) }
        p.add(egui::Shape::mesh(body));
        p.add(egui::Shape::line(line, Stroke::new(1.5_f32, ink)));
    }
    // The playhead, as in the timeline.
    let resp = ui.interact(slot(0).union(foot(0)), base.with(0), Sense::click()).on_hover_text("Show or hide the onion skin");
    if resp.clicked() { v.onion = !v.onion }
    let ink = if resp.hovered() { theme::accent_hot() } else if v.onion { theme::accent() } else { theme::off() };
    p.vline(mid, high(1.0) - 4.0..=floor, Stroke::new(2.0_f32, ink));
    p.circle_filled(foot(0).center() + vec2(0.0, 2.0), 4.0, ink);
    for (q, ink, level, on) in dots {
        p.circle_filled(q, if on { 6.0 } else { 4.5 }, theme::panel());
        p.circle_filled(q, if on { 4.5 } else { 3.0 }, if on { theme::strong() } else { ink });
        if on {
            // On a tag, readable over the curve.
            let g = p.layout_no_wrap(format!("{:.0}%", level * 100.0), font.clone(), theme::strong());
            let tag = Rect::from_center_size(q - vec2(0.0, 17.0), g.size() + vec2(10.0, 4.0));
            p.rect_filled(tag, 7.0, theme::hover());
            p.galley(tag.center() - g.size() / 2.0, g, theme::strong());
        }
    }
    // Only there when there is something to put back.
    if !v.onion_levels.is_empty() {
        let b = Rect::from_min_size(r.min, vec2(20.0, 20.0));
        let resp = ui.interact(b, base.with("reset"), Sense::click()).on_hover_text("Default curve");
        icons::paint(ui.painter(), b.center(), 14.0, &ic::LOOP_BACK, if resp.hovered() { theme::strong() } else { theme::dim() });
        if resp.clicked() { v.onion_levels.clear() }
    }
    ui.add_space(4.0);
    whole_opacity(ui, v);
}
/// The opacity of the whole onion skin: its switch, a fine line with a round knob, the value.
fn whole_opacity(ui: &mut Ui, v: &mut canvas::View) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let base = ui.id().with("onion whole");
    let y = r.center().y;
    let b = Rect::from_min_size(r.min, vec2(24.0, 24.0));
    let resp = ui.interact(b, base.with("switch"), Sense::click()).on_hover_text("Show or hide the onion skin");
    if resp.clicked() { v.onion = !v.onion }
    icons::paint(ui.painter(), b.center(), 16.0, if v.onion { &ic::ONIONSKIN_ON } else { &ic::ONIONSKIN_OFF }, if resp.hovered() { theme::strong() } else if v.onion { theme::soft() } else { theme::off() });
    let (a, z) = (b.max.x + 12.0, r.max.x - 46.0);
    let resp = ui.interact(Rect::from_min_max(pos2(a - 8.0, r.min.y), pos2(z + 8.0, r.max.y)), base, Sense::click_and_drag());
    let down = resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
    if resp.double_clicked() { v.onion_opacity = 0.35 }
    else if let (true, Some(q)) = (down, resp.interact_pointer_pos()) {
        v.onion_opacity = (((q.x - a) / (z - a).max(1.0)).clamp(0.05, 1.0) * 100.0).round() / 100.0;
        v.onion = true;
    }
    let hot = resp.hovered() || down;
    let t = ui.ctx().animate_value_with_time(base.with("ease"), v.onion_opacity, if down { 0.0 } else { 0.14 });
    let grow = ui.ctx().animate_bool_with_time(base.with("hot"), hot, 0.1);
    let ink = if !v.onion { theme::off() } else if hot { theme::accent_hot() } else { theme::accent() };
    let p = ui.painter();
    widgets::fine_line(p, (a, z), y, t, grow, ink, theme::widget(), 1.0);
    p.text(pos2(r.max.x - 2.0, y), egui::Align2::RIGHT_CENTER, format!("{:.0}%", v.onion_opacity * 100.0), egui::FontId::proportional(12.0), if hot { theme::strong() } else if v.onion { theme::text() } else { theme::off() });
    resp.on_hover_text("Global opacity");
}

pub fn scene_panel(ui: &mut Ui, st: &mut Studio) {
    section(ui, &ic::SCENE_DATA, "Scene", |ui| scene(ui, st));
    section(ui, &ic::ONIONSKIN_ON, "Onion skin", |ui| onion_panel(ui, st));
    section(ui, &ic::VIEW3D, "View", |ui| {
        let mut rot = st.view.rot;
        widgets::slider(ui, "Rotation", &mut rot, -180.0..=180.0);
        if rot != st.view.rot { st.view.turn_to(rot) }
        crate::widgets::check(ui, &mut st.view.flip, "Flip horizontally");
        crate::widgets::check(ui, &mut st.view.grid, "Grid");
        crate::widgets::check(ui, &mut st.view.safe, "Safe areas");
    });
}
/// The selected object: a layer adds its blending, effects and level to what every object has.
pub fn properties(ui: &mut Ui, st: &mut Studio) {
    let (f, auto, id) = (st.frame as f32, st.prefs.auto_key, st.obj);
    let Some(o) = st.project.object(id) else { ui.weak("Nothing selected"); return };
    let (parent, kind, hook) = (o.parent, o.kind, o.parent_hook);
    let column = st.project.column_of(id);
    let options: Vec<(u32, String)> = st.project.objects.iter()
        .filter(|p| p.kind != ObjKind::Group && st.project.can_parent(id, p.id)).map(|p| (p.id, p.name.clone())).collect();
    let hooks: Vec<u32> = parent.and_then(|p| st.project.column_of(p)).and_then(|c| st.project.levels.get(&st.project.columns[c].level))
        .map_or(vec![], |l| l.hooks.keys().copied().collect());
    let label = parent.map_or("None".to_string(), |p| st.project.name_of(p).to_string());
    let mut to = parent;
    let title = match kind { ObjKind::Column => "Layer", ObjKind::Peg => "Peg", ObjKind::Camera => "Camera", ObjKind::Group => "Group" };
    section(ui, kind_icon(kind), title, |ui| {
        let Some(o) = st.project.object_mut(id) else { return };
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut o.name).margin(egui::vec2(8.0, 4.0)).desired_width((ui.available_width() - 48.0).max(40.0)));
            icons::switch(ui, &mut o.pinned, &ic::PINNED, &ic::UNPINNED, "Pin: inverse kinematics stops here");
        });
        channel_row(ui, &mut o.channels[OPACITY], f, auto);
        if let Some(c) = column {
            widgets::row(ui, "Blend mode", None, |ui| blend_combo(ui, st, id, 92.0));
            let c = &mut st.project.columns[c];
            widgets::row(ui, "Onion skin", None, |ui| icons::switch(ui, &mut c.onion, &ic::ONIONSKIN_ON, &ic::ONIONSKIN_OFF, "Onion skin on this layer"));
        }
        if kind == ObjKind::Group {
            widgets::row(ui, "Blend mode", None, |ui| blend_combo(ui, st, id, 92.0));
            if let Some(g) = st.project.group_mut(id) {
                widgets::row(ui, "Visible", None, |ui| icons::switch(ui, &mut g.visible, &ic::HIDE_OFF, &ic::HIDE_ON, "Show or hide the whole group"));
                widgets::row(ui, "Locked", None, |ui| icons::switch(ui, &mut g.locked, &ic::LOCKED, &ic::UNLOCKED, "Lock every layer inside"));
                widgets::row(ui, "Onion skin", None, |ui| icons::switch(ui, &mut g.onion, &ic::ONIONSKIN_ON, &ic::ONIONSKIN_OFF, "Onion skin on every layer inside"));
                widgets::row(ui, "Lit on the light table", None, |ui| icons::switch(ui, &mut g.light, &ic::LIGHT, &ic::LIGHT_POINT, "The layers inside never fade"));
            }
        }
        if kind != ObjKind::Group { widgets::sub(ui, "Hierarchy", |ui| {
            widgets::row(ui, "Parent", None, |ui| egui::ComboBox::from_id_salt("parent").selected_text(label).show_ui(ui, |ui| {
                ui.selectable_value(&mut to, None, "None");
                for (p, n) in options { ui.selectable_value(&mut to, Some(p), n); }
            }));
            let Some(o) = st.project.object_mut(id).filter(|_| !hooks.is_empty()) else { return };
            widgets::row(ui, "Follow", None, |ui| egui::ComboBox::from_id_salt("phook").selected_text(hook.map_or("Center".into(), |h| format!("Hook {h}"))).show_ui(ui, |ui| {
                ui.selectable_value(&mut o.parent_hook, None, "Center");
                for h in hooks { ui.selectable_value(&mut o.parent_hook, Some(h), format!("Hook {h}")); }
            }));
        }); }
    });
    section(ui, &ic::CON_TRANSFORM, "Transform", |ui| {
        let Some(o) = st.project.object_mut(id) else { return };
        for (name, list) in [("Placement", &[POS_X, POS_Y, ROT][..]), ("Size", &[SCALE_X, SCALE_Y]), ("Shear and pivot", &[SHEAR_X, SHEAR_Y, CENTER_X, CENTER_Y])] {
            widgets::sub(ui, name, |ui| for c in list { channel_row(ui, &mut o.channels[*c], f, auto) });
        }
        ui.horizontal(|ui| {
            if icons::labeled(ui, &ic::KEY_HLT, "Key all").clicked() {
                for c in o.channels.iter_mut().filter(|c| !c.locked && c.visible && c.style.is_none()) { let v = c.base(f); c.set_key(f, v); }
            }
            if icons::labeled(ui, &ic::LOOP_BACK, "Reset").on_hover_text("Remove all animation on this object").clicked() {
                let fresh = StageObject::new(0, String::new(), kind);
                for (c, d) in o.channels.iter_mut().zip(fresh.channels) { if !c.locked { c.keys.clear(); c.modifiers.clear(); c.default = d.default } }
            }
        });
    });
    if column.is_some() || kind == ObjKind::Group {
        section(ui, &ic::SHADERFX, "Effects", |ui| {
            ui.horizontal(|ui| add_fx(ui, st, id, false));
            let fx = st.project.graph.chain(id).map(|c| c.fx).unwrap_or_default();
            fx_popover(ui, st, &fx);
        });
        if let Some(c) = column { section(ui, &ic::IMAGE_DATA, "Level", |ui| level(ui, st, c)); }
        section(ui, &ic::ONIONSKIN_ON, "Onion skin", |ui| onion_panel(ui, st));
    }
    if to != parent { rig::parent_keep(&mut st.project, id, to, f, auto); }
}
fn kind_icon(k: ObjKind) -> &'static icons::Icon {
    match k { ObjKind::Column => &ic::RENDERLAYERS, ObjKind::Peg => &ic::EMPTY_AXIS, ObjKind::Camera => &ic::OUTLINER_OB_CAMERA, ObjKind::Group => &ic::FILE_FOLDER }
}

fn level(ui: &mut Ui, st: &mut Studio, col: usize) {
    let Some(c) = st.project.columns.get(col) else { ui.weak("No layer"); return };
    if let Some(v) = c.clip.clone() {
        ui.label(egui::RichText::new(v.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()).color(theme::text()));
        ui.weak(format!("Video, {} × {}, {:.1} s, locked", v.w, v.h, v.seconds));
        crate::timeline::clip_menu(ui, st, col);
        return;
    }
    let level = c.level;
    // A level can be shown by several columns: keep what any of them exposes.
    let used: Vec<u32> = st.project.columns.iter().filter(|c| c.level == level).flat_map(|c| c.cells.iter().flatten().copied()).collect();
    let pal = st.project.column_colors(col, st.frame).into_owned();
    let mut convert = None;
    let Some(l) = st.project.levels.get_mut(&level) else { return };
    ui.horizontal(|ui| { icons::inline(ui, level_icon(l.kind)); ui.text_edit_singleline(&mut l.name) });
    let kind = match l.kind { LevelKind::Vector => "Toonz Vector", LevelKind::Toonz => "Toonz Raster", LevelKind::Raster => "Raster" };
    ui.weak(format!("{kind} level, {} drawings, {} hooks", l.drawings.len(), l.hooks.len()));
    ui.horizontal_wrapped(|ui| {
        if icons::labeled(ui, &ic::TRASH, "Remove unused").on_hover_text("Delete drawings not exposed in the Xsheet").clicked() {
            l.drawings.retain(|n, _| used.contains(n));
        }
        if l.kind != LevelKind::Raster && icons::labeled(ui, &ic::IMAGE, "To raster").on_hover_text("Convert every drawing to full colour").clicked() { convert = Some(LevelKind::Raster) }
        if l.kind == LevelKind::Vector && icons::labeled(ui, &ic::TEXTURE, "To Toonz raster").clicked() { convert = Some(LevelKind::Toonz) }
    });
    if let Some(k) = convert {
        convert_level(&mut st.project, level, k, &pal);
        // Painted in: the colours no longer follow the styles.
        if k == LevelKind::Raster { st.project.drop_style_curves(level, 0); st.curves.forget() }
    }
}
pub fn level_icon(k: LevelKind) -> &'static icons::Icon {
    match k { LevelKind::Raster => &ic::IMAGE_DATA, LevelKind::Vector => &ic::CURVE_DATA, LevelKind::Toonz => &ic::TEXTURE_DATA }
}
pub fn convert_level(p: &mut Project, level: u32, k: LevelKind, pal: &[[u8; 4]]) {
    let (w, h) = (p.width, p.height);
    let Some(l) = p.levels.get_mut(&level) else { return };
    let origin = Mat::translate(w as f32 / 2.0, h as f32 / 2.0);
    for d in l.drawings.values_mut() {
        let new = match (&*d, k) {
            (Drawing::Vector(v), LevelKind::Raster) => {
                let mut pm = crate::node_fx::blank(w, h);
                crate::render::draw_vector(&mut pm, v, pal, origin);
                Drawing::Raster(std::sync::Arc::new(Raster::of(w, h, pm.take())))
            }
            (Drawing::Toonz(c), LevelKind::Raster) => Drawing::Raster(std::sync::Arc::new(Raster::of(c.w, c.h, c.bytes(pal)))),
            (Drawing::Vector(v), LevelKind::Toonz) => {
                let mut c = rt::Cm::new(w, h);
                // Stroke by stroke, so every pixel keeps the index of the style that drew it.
                for s in &v.strokes {
                    let mut pm = crate::node_fx::blank(w, h);
                    let one = Vector::of(vec![VStroke { style: 0, ..s.clone() }]);
                    crate::render::draw_vector(&mut pm, &one, &[[0, 0, 0, 255]], origin);
                    let style = s.style as u32 + 1;
                    for (p, a) in c.px.edit().iter_mut().zip(pm.pixels()) {
                        let a = a.alpha() as u32;
                        if s.fill { if a > 127 { let (i, _, t) = rt::unpack(*p); *p = rt::pack(i, style, t) } }
                        else if a > 0 { *p = rt::Cm::ink_px(*p, a, style, false, false) }
                    }
                }
                c.px.trim();
                Drawing::Toonz(std::sync::Arc::new(c))
            }
            _ => continue,
        };
        *d = new;
    }
    l.kind = k;
}

fn scene(ui: &mut Ui, st: &mut Studio) {
    let mut setup = false;
    let p = &mut st.project;
    ui.add(egui::TextEdit::singleline(&mut p.name).margin(egui::vec2(8.0, 4.0)).desired_width((ui.available_width() - 12.0).max(40.0)));
    widgets::sub(ui, "Camera", |ui| {
        widgets::row(ui, "Width", None, |ui| ui.add(egui::DragValue::new(&mut p.width).range(16..=7680)));
        widgets::row(ui, "Height", None, |ui| ui.add(egui::DragValue::new(&mut p.height).range(16..=7680)));
    });
    if icons::labeled(ui, &ic::SETTINGS, "Setup Document…").clicked() { setup = true }
    widgets::row(ui, "Frames per second", None, |ui| ui.add(egui::DragValue::new(&mut p.fps).range(1.0..=120.0)));
    let mut c = [p.background[0], p.background[1], p.background[2]];
    if widgets::row(ui, "Background", None, |ui| color_picker::button(ui, "background", &mut c)).0 { p.background = [c[0], c[1], c[2], p.background[3]] }
    let mut clear = p.background[3] == 0;
    if widgets::check(ui, &mut clear, "Transparent background").clicked() { p.background[3] = if clear { 0 } else { 255 } }
    if setup { st.setup_document() }
}

pub fn outliner_header(ui: &mut Ui, st: &mut Studio) {
    for (k, icon, n) in [(ObjKind::Peg, &ic::EMPTY_AXIS, "Peg"), (ObjKind::Camera, &ic::OUTLINER_OB_CAMERA, "Camera")] {
        if icons::labeled(ui, icon, n).on_hover_text("Add").clicked() {
            let i = st.project.objects.iter().filter(|o| o.kind == k).count() + 1;
            st.obj = st.project.add_object(format!("{n}{i}"), k);
        }
    }
    let Some(o) = st.project.object(st.obj) else { return };
    let (kind, id) = (o.kind, o.id);
    if kind == ObjKind::Camera && id != st.project.camera && icons::btn(ui, &ic::VIEW_CAMERA, "Use this camera").clicked() { st.project.camera = id }
    if kind == ObjKind::Group && icons::btn(ui, &ic::TRASH, "Ungroup").clicked() { st.project.ungroup(id); st.obj = st.project.camera; return }
    if !matches!(kind, ObjKind::Column | ObjKind::Group) && id != st.project.camera && icons::btn(ui, &ic::TRASH, "Delete").clicked() {
        st.project.remove_object(id);
        st.obj = st.project.camera;
    }
}
/// Step from a parent to its children in the Stage panel.
const INDENT: f32 = 24.0;
/// Peg / camera / layer hierarchy. Drag a row onto another to parent it.
pub fn outliner(ui: &mut Ui, st: &mut Studio) {
    let mut drop = None;
    egui::ScrollArea::vertical().auto_shrink(false).show_list(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let roots: Vec<u32> = st.project.objects.iter().filter(|o| o.parent.is_none()).map(|o| o.id).collect();
        let order = rows(&st.project);
        let mut row = 0;
        for r in roots { node(ui, st, r, 0, &mut row, &mut drop, &order) }
        let (_, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ui.available_height().max(24.0)), Sense::hover());
        if let Some(c) = resp.dnd_release_payload::<u32>() { drop = Some((*c, None)) }
    });
    if let Some((child, parent)) = drop {
        if !rig::parent_keep(&mut st.project, child, parent, st.frame as f32, st.prefs.auto_key) { st.status = "That link would create a loop".into() }
    }
}
/// The Stage panel's rows, top to bottom: each object followed by its children.
pub fn rows(p: &Project) -> Vec<u32> {
    fn walk(p: &Project, id: u32, out: &mut Vec<u32>) {
        out.push(id);
        for o in p.objects.iter().filter(|o| o.parent == Some(id)) { walk(p, o.id, out) }
    }
    let mut out = vec![];
    for o in p.objects.iter().filter(|o| o.parent.is_none()) { walk(p, o.id, &mut out) }
    out
}
fn node(ui: &mut Ui, st: &mut Studio, id: u32, depth: usize, row: &mut usize, drop: &mut Option<(u32, Option<u32>)>, order: &[u32]) {
    let Some(o) = st.project.object(id) else { return };
    let kind = o.kind;
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 27.0), Sense::click_and_drag());
    *row += 1;
    let p = ui.painter();
    let also = st.obj != id && st.sheet.layers.contains(&id) && st.sheet.layers.contains(&st.obj);
    let fill = if st.obj == id { theme::accent() } else if also { theme::mix(theme::accent(), theme::card(), 0.55) } else if resp.hovered() { theme::hover() } else if *row % 2 == 0 { theme::card() } else { theme::panel() };
    p.rect_filled(r, 10.0, fill);
    let x = r.min.x + 20.0 + depth as f32 * INDENT;
    // A child hangs from its parent's icon.
    if depth > 0 {
        let (px, line) = (x - INDENT, Stroke::new(1.0_f32, theme::mix(theme::text(), theme::panel(), 0.55)));
        p.line_segment([pos2(px, r.min.y - 3.0), pos2(px, r.center().y)], line);
        p.line_segment([pos2(px, r.center().y), pos2(x - 11.0, r.center().y)], line);
    }
    icons::paint(p, pos2(x, r.center().y), 20.0, kind_icon(o.kind), theme::text());
    p.with_clip_rect(Rect::from_min_max(r.min, pos2(r.max.x - 64.0, r.max.y)).intersect(p.clip_rect())).text(pos2(x + 17.0, r.center().y), egui::Align2::LEFT_CENTER, &o.name, egui::FontId::proportional(13.0), theme::text());
    if id == st.project.camera { icons::paint(p, pos2(r.max.x - 42.0, r.center().y), 18.0, &ic::VIEW_CAMERA, theme::select()) }
    if o.pinned { icons::paint(p, pos2(r.max.x - 60.0, r.center().y), 16.0, &ic::PINNED, theme::select()) }
    if let Some(c) = st.project.column_of(id) {
        let vis = st.project.columns[c].visible;
        let er = Rect::from_center_size(pos2(r.max.x - 18.0, r.center().y), vec2(26.0, 26.0));
        icons::paint(p, er.center(), 18.0, if vis { &ic::HIDE_OFF } else { &ic::HIDE_ON }, theme::text());
        if ui.interact(er, ui.id().with(("eye", id)), Sense::click()).clicked() { st.project.columns[c].visible = !vis }
    }
    resp.context_menu(|ui| {
        // A row outside the selection is picked alone first, as in the timeline.
        if !crate::timeline::selected_objects(st).contains(&id) { crate::timeline::pick_object(st, id, false, false, order) }
        let mut done = true;
        let is_cam = kind == ObjKind::Camera;
        if icons::labeled(ui, &ic::RESTRICT_SELECT_OFF, "Select").clicked() { match st.project.column_of(id) { Some(c) => st.select_column(c), None if kind == ObjKind::Group => st.select_group(id), None => st.obj = id } }
        else if is_cam && id != st.project.camera && icons::labeled(ui, &ic::VIEW_CAMERA, "Use this camera").clicked() { st.project.camera = id }
        else if kind != ObjKind::Group && {
            // The selected layers together when this is one of them.
            let sel = crate::timeline::selected_objects(st);
            let objs = if sel.contains(&id) { sel } else { vec![id] };
            crate::timeline::parent_menu(ui, st, &objs)
        } {}
        else if kind == ObjKind::Group && icons::labeled(ui, &ic::LOOP_BACK, "Ungroup").clicked() { st.project.ungroup(id); st.obj = st.project.camera }
        else if matches!(kind, ObjKind::Peg) || (is_cam && id != st.project.camera) { if icons::labeled(ui, &ic::TRASH, "Delete").clicked() { st.project.remove_object(id); st.obj = st.project.camera } else { done = false } }
        else { done = false }
        if done { ui.close_menu() }
    });
    resp.dnd_set_drag_payload(id);
    // A pen slips a little as it taps: a drag let go on its own row is a click too.
    let slipped = resp.drag_stopped() && ui.input(|i| i.pointer.interact_pos()).is_some_and(|q| r.contains(q));
    if resp.clicked() || slipped {
        let m = ui.input(|i| i.modifiers);
        crate::timeline::pick_object(st, id, m.command, m.shift, order);
    }
    if resp.dnd_hover_payload::<u32>().is_some_and(|c| *c != id) { ui.painter().rect_stroke(r.shrink(0.5), 10.0, Stroke::new(1.0_f32, theme::select())); }
    if let Some(c) = resp.dnd_release_payload::<u32>() { if *c != id && kind != ObjKind::Group && st.project.group(*c).is_none() { *drop = Some((*c, Some(id))) } }
    let kids: Vec<u32> = st.project.objects.iter().filter(|o| o.parent == Some(id)).map(|o| o.id).collect();
    for k in kids { node(ui, st, k, depth + 1, row, drop, order) }
}

// ---------------------------------------------------------------- palette

/// What the Color panel keeps: the wheel, which numbers it shows, and the reference picture.
pub struct PaletteUi { pub picker: color_picker::State, by_hue: bool, pub reference: crate::reference::Reference,
    /// Styles selected, and the level they are of.
    pub picked: (u32, std::collections::BTreeSet<usize>),
    pub clip: Vec<crate::styles::Copied>,
    /// The pointer is on the panel: Ctrl C and Ctrl V are for the styles.
    pub hover: bool }
impl Default for PaletteUi { fn default() -> Self { PaletteUi { picker: Default::default(), by_hue: true, reference: Default::default(), picked: Default::default(), clip: vec![], hover: false } } }

/// The wheel and the opacity, the numbers in the advanced panel, the styles of the layers that
/// draw with styles, then the reference picture if it is wanted.
pub fn color(ui: &mut Ui, st: &mut Studio) {
    // The wheel gives way so that the opacity and the first styles under it show without scrolling.
    let rows = if st.styled() { st.palette().len() / styles_per_row(ui) + 1 } else { 0 };
    let most = (ui.clip_rect().height() - 62.0 - if rows > 0 { 24.0 + 30.0 * rows.min(2) as f32 } else { 0.0 }).max(130.0);
    let mut c = st.color;
    let mut state = std::mem::take(&mut st.pal.picker);
    st.pal.hover = ui.rect_contains_pointer(ui.clip_rect());
    let mut hit = color_picker::show_with(ui, &mut state, &mut c, most, &mut |r| { r.context_menu(|ui| { let i = st.style; crate::styles::key_menu(ui, st, &[i]) }); });
    hit |= color_picker::alpha(ui, &mut c);
    if st.prefs.color_advanced {
        ui.add_space(3.0);
        widgets::centered(ui, "numbers", |ui| widgets::choose(ui, &mut st.pal.by_hue, &[(true, "HSV", "Hue, saturation and value"), (false, "RGB", "Red, green and blue")]));
        hit |= color_picker::channels(ui, &mut state, &mut c, st.pal.by_hue);
    }
    if hit { st.set_color(c) }
    st.pal.picker = state;
    if st.styled() {
        ui.add_space(8.0);
        swatches(ui, st);
    }
    if st.prefs.color_reference {
        ui.add_space(6.0);
        section(ui, &ic::IMAGE_RGB, "Reference", |ui| crate::reference::section(ui, st));
    }
    // The last line never touches the edge of the panel.
    ui.add_space(12.0);
}
fn styles_per_row(ui: &Ui) -> usize { (((ui.available_width() + 8.0) / 32.0).floor() as usize).clamp(1, 10) }
/// The active layer's palette as a centred grid. Each Toonz raster or vector layer has its own.
fn swatches(ui: &mut Ui, st: &mut Studio) {
    let pal = st.palette();
    let n = pal.len();
    let picked = st.picked_styles();
    let per = styles_per_row(ui);
    let mut add = false;
    let mut remove = None;
    let cells: Vec<usize> = (0..=n).collect();
    for (k, line) in cells.chunks(per).enumerate() {
        ui.push_id(k, |ui| widgets::centered(ui, "sw", |ui| for i in line {
            match pal.get(*i).copied() {
                Some(c) => {
                    let key = st.project.style_animated(st.col, *i).then(|| st.project.style_keyed(st.col, *i, st.frame));
                    let tip = match key { None => "", Some(true) => ", keyframe here", Some(false) => ", animated" };
                    let r = swatch(ui, c, st.style == *i, picked.len() > 1 && picked.contains(i), key).on_hover_text(format!("Style {i}{tip}"));
                    if r.clicked() { let m = ui.input(|i| i.modifiers); st.click_style(*i, m.command, m.shift) }
                    // A right click on a style of the selection is about all of it.
                    let list = if picked.contains(i) { picked.clone() } else { vec![*i] };
                    r.context_menu(|ui| {
                        crate::styles::key_menu(ui, st, &list);
                        ui.separator();
                        crate::styles::copy_menu(ui, st, &list);
                        ui.separator();
                        if icons::labeled(ui, &ic::EYEDROPPER, "Use this style").clicked() { st.pick_style(*i); ui.close_menu() }
                        if icons::labeled(ui, &ic::COLOR, "Set to the current colour").clicked() {
                            let c = st.color;
                            st.project.paint_style(st.col, *i, st.frame, c, st.prefs.auto_key);
                            ui.close_menu()
                        }
                        if icons::labeled(ui, &ic::ADD, "New style from it").clicked() {
                            if let Some(p) = st.palette_mut() { p.push(c); st.style = p.len() - 1 }
                            ui.close_menu()
                        }
                        // The last style can go: no drawing can be using a style added after it.
                        if *i + 1 == n && n > 1 && icons::labeled(ui, &ic::TRASH, "Remove this style").on_hover_text("Lines still using it turn transparent").clicked() { remove = Some(*i); ui.close_menu() }
                    });
                }
                None => {
                    let (r, resp) = ui.allocate_exact_size(vec2(25.0, 25.0), Sense::click());
                    ui.painter().rect(r, 12.5, if resp.hovered() { theme::hover() } else { theme::card() }, Stroke::NONE);
                    icons::paint(ui.painter(), r.center(), 15.0, &ic::ADD, theme::soft());
                    let resp = resp.on_hover_text("New style from the current colour");
                    add = resp.clicked();
                    resp.context_menu(|ui| crate::styles::copy_menu(ui, st, &[]));
                }
            }
        }));
    }
    if add {
        let c = st.color;
        if let Some(p) = st.palette_mut() { p.push(c); st.style = n }
    }
    if let Some(i) = remove {
        if let Some(p) = st.palette_mut() { p.truncate(i) }
        let level = st.project.columns[st.col].level;
        st.project.drop_style_curves(level, i);
        st.curves.forget();
        if st.style >= i { st.pick_style(i - 1) }
    }
}
/// `on`: the active style. `picked`: one of several selected. `key`: animated, with a key here or not.
fn swatch(ui: &mut Ui, c: [u8; 4], on: bool, picked: bool, key: Option<bool>) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(25.0, 25.0), Sense::click());
    ui.painter().rect_filled(r, 12.5, Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]));
    ui.painter().rect_stroke(r, 12.5, if on { Stroke::new(2.5_f32, theme::select()) } else if picked { Stroke::new(2.0_f32, theme::strong()) } else { Stroke::new(1.0_f32, theme::outline()) });
    if let Some(here) = key {
        let (o, k) = (r.right_bottom() - vec2(4.0, 4.0), 5.0);
        let q = vec![o - vec2(0.0, k), o + vec2(k, 0.0), o + vec2(0.0, k), o - vec2(k, 0.0)];
        ui.painter().add(egui::Shape::convex_polygon(q, if here { theme::strong() } else { theme::card() }, Stroke::new(1.3_f32, if here { theme::card() } else { theme::strong() })));
    }
    resp
}
// ---------------------------------------------------------------- transport & export

pub const TRANSPORT_W: f32 = 452.0;
/// Playback controls, in the middle of the bottom panel.
pub fn transport(ui: &mut Ui, st: &mut Studio) {
    let (a, b) = st.project.play_range();
    let full = ui.available_width() >= TRANSPORT_W - 1.0;
    ui.spacing_mut().item_spacing = vec2(3.0, 0.0);
    widgets::centered(ui, "play", |ui| {
        let auto = st.prefs.auto_key;
        icons::toggle(ui, &mut st.prefs.auto_key, if auto { &ic::RECORD_ON } else { &ic::RECORD_OFF }, "Auto key: changing a value adds its keyframe by itself");
        let mut f = st.frame + 1;
        if ui.add_sized([46.0, 24.0], egui::DragValue::new(&mut f).range(1..=99999)).on_hover_text("Current frame").changed() { st.frame = f - 1 }
        ui.add_space(4.0);
        if full && icons::btn(ui, &ic::REW, "First frame  (Home)").clicked() { st.frame = a }
        if icons::btn(ui, &ic::PREV_KEYFRAME, "Previous key or drawing").clicked() { st.jump(false) }
        if icons::btn(ui, &ic::FRAME_PREV, "Previous frame  (Left)").clicked() { st.frame = st.frame.saturating_sub(1) }
        let (r, resp) = ui.allocate_exact_size(vec2(38.0, 28.0), Sense::click());
        ui.painter().rect_filled(r, 12.0, if resp.hovered() { theme::accent_hot() } else { theme::accent() });
        icons::paint(ui.painter(), r.center(), 20.0, if st.playing { &ic::PAUSE } else { &ic::PLAY }, theme::on_accent());
        if resp.on_hover_text("Play / pause  (Space)").clicked() { st.toggle_play() }
        if icons::btn(ui, &ic::FRAME_NEXT, "Next frame  (Right)").clicked() { st.frame += 1 }
        if icons::btn(ui, &ic::NEXT_KEYFRAME, "Next key or drawing").clicked() { st.jump(true) }
        if full && icons::btn(ui, &ic::FF, "Last frame  (End)").clicked() { st.frame = b }
        ui.add_space(4.0);
        icons::toggle(ui, &mut st.loop_play, &ic::FILE_REFRESH, "Loop playback");
        if icons::toggle(ui, &mut st.ping_pong, &ic::ARROW_LEFTRIGHT, "Ping-pong playback").changed() && st.ping_pong { st.loop_play = true }
        // While playing, show the speed really reached.
        let text = if st.playing { format!("{:.0}/{:.0} fps", st.real_fps, st.project.fps) } else { format!("{} fps", st.project.fps) };
        egui::ComboBox::from_id_salt("fps").width(76.0).truncate().selected_text(text).show_ui(ui, |ui| {
            for f in [6.0, 8.0, 12.0, 15.0, 24.0, 25.0, 30.0, 48.0, 60.0] { ui.selectable_value(&mut st.project.fps, f, format!("{f} fps")); }
        });
    });
}
pub fn zoom(ui: &mut Ui, st: &mut Studio) {
    if icons::btn(ui, &ic::ZOOM_IN, "Zoom in").clicked() { st.sheet.cell_w = (st.sheet.cell_w * 1.25).min(96.0) }
    if icons::btn(ui, &ic::ZOOM_OUT, "Zoom out").clicked() { st.sheet.cell_w = (st.sheet.cell_w * 0.8).max(crate::timeline::MIN_CELL) }
}
/// Play range and horizontal zoom, laid out from the right edge.
pub fn range(ui: &mut Ui, st: &mut Studio, zoom: bool) {
    ui.spacing_mut().item_spacing.x = 4.0;
    if zoom { self::zoom(ui, st) }
    let (a, b) = st.project.play_range();
    let (mut x, mut y) = (a + 1, b + 1);
    let r2 = ui.add_sized([44.0, 24.0], egui::DragValue::new(&mut y).range(x..=99999)).on_hover_text("Last frame played").changed();
    ui.weak("End");
    let r1 = ui.add_sized([44.0, 24.0], egui::DragValue::new(&mut x).range(1..=y)).on_hover_text("First frame played").changed();
    ui.weak("Start");
    if r1 || r2 { st.project.range = Some((x - 1, y - 1)) }
    if st.project.range.is_some() && icons::btn(ui, &ic::X, "Play the whole scene").clicked() { st.project.range = None }
}

pub fn export_window(ctx: &egui::Context, st: &mut Studio) { crate::export_view::window(ctx, st) }

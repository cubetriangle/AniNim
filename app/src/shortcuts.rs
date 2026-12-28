//! Rebindable keyboard shortcuts.
use crate::app::Studio;
use crate::areas::{Editor, Workspace};
use crate::model::LevelKind;
use crate::tools::{Tool, TOOLS};
use crate::{repeat, timeline};
use eframe::egui::{self, Event, Key, Modifiers};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Play, NextFrame, PrevFrame, FirstFrame, LastFrame, NextKey, PrevKey,
    NewLayer, NewRasterLayer, NewVectorLayer, NewToonzLayer, NewGroup, GroupLayers, DuplicateLayers, Parent, Unparent, NewDrawing, Duplicate, RepeatFrames, SelectFrames, Delete, DeleteBack, Reverse, Loop, LayerUp, LayerDown,
    Undo, Redo, Repeat, New, Open, Save, SaveAs, Export, Preferences,
    Fit, ResetRotation, CameraView, FollowCamera, Onion, LightTable, PegsAlign, PegsBack, PegsShow, Effects, Grid, Flip, BrushBigger, BrushSmaller,
    ModeDraw, ModeXsheet, ModeAnimate, ModeCompose,
    /// The Color Picker set on the final image; `Tool(StylePicker)` sets it on the active layer.
    PickImage,
    Tool(Tool),
}
use Action as A;

/// Shortcuts are written with Ctrl everywhere; a Mac has ⌘ for them. Only turning the view with
/// Space keeps Ctrl there: ⌘ Space belongs to the system.
pub fn shown(t: &str) -> std::borrow::Cow<'_, str> { if cfg!(target_os = "macos") { on_mac(t) } else { t.into() } }
fn on_mac(t: &str) -> std::borrow::Cow<'_, str> { if t.contains("Ctrl") && !t.contains("Space") { t.replace("Ctrl", "⌘").into() } else { t.into() } }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Binding { pub key: Key, pub ctrl: bool, pub shift: bool, pub alt: bool }
impl Binding {
    fn new(key: Key, m: &str) -> Self { Binding { key, ctrl: m.contains('c'), shift: m.contains('s'), alt: m.contains('a') } }
    pub fn text(&self) -> String {
        let mut t = String::new();
        for (on, n) in [(self.ctrl, "Ctrl + "), (self.alt, "Alt + "), (self.shift, "Shift + ")] { if on { t += n } }
        t + self.key.name()
    }
    /// `text` as the interface shows it.
    pub fn label(&self) -> String { shown(&self.text()).into_owned() }
    pub fn parse(t: &str) -> Option<Self> {
        let mut b = Binding { key: Key::A, ctrl: false, shift: false, alt: false };
        let mut parts: Vec<&str> = t.split(" + ").collect();
        b.key = Key::from_name(parts.pop()?)?;
        for p in parts { match p { "Ctrl" => b.ctrl = true, "Alt" => b.alt = true, "Shift" => b.shift = true, _ => return None } }
        Some(b)
    }
    pub fn matches(&self, key: Key, m: &Modifiers) -> bool { self.key == key && self.ctrl == m.command && self.shift == m.shift && self.alt == m.alt }
}

pub struct Def { pub action: Action, pub id: String, pub name: String, pub group: &'static str, pub default: Option<Binding> }

/// Every rebindable command, in display order.
pub fn all() -> Vec<Def> {
    let mut v = vec![];
    let mut add = |group: &'static str, action: Action, name: &str, k: Option<(Key, &str)>| {
        let id = match action { A::Tool(t) => format!("Tool{t:?}"),
            // Its name when it was a tool, which shortcuts, pies and addons keep.
            A::PickImage => "ToolRgbPicker".into(),
            a => format!("{a:?}") };
        v.push(Def { action, id, name: name.into(), group, default: k.map(|k| Binding::new(k.0, k.1)) });
    };
    add("Playback", A::Play, "Play / pause", Some((Key::Space, "")));
    add("Playback", A::NextFrame, "Next frame", Some((Key::ArrowRight, "")));
    add("Playback", A::PrevFrame, "Previous frame", Some((Key::ArrowLeft, "")));
    add("Playback", A::NextKey, "Next key or drawing", Some((Key::ArrowRight, "c")));
    add("Playback", A::PrevKey, "Previous key or drawing", Some((Key::ArrowLeft, "c")));
    add("Playback", A::FirstFrame, "First frame", Some((Key::Home, "")));
    add("Playback", A::LastFrame, "Last frame", Some((Key::End, "")));
    add("Layers and drawings", A::NewLayer, "New layer (default type)", Some((Key::N, "a")));
    add("Layers and drawings", A::NewVectorLayer, "New vector layer", Some((Key::V, "a")));
    add("Layers and drawings", A::NewRasterLayer, "New raster layer", None);
    add("Layers and drawings", A::NewToonzLayer, "New Toonz Raster layer", Some((Key::T, "a")));
    add("Layers and drawings", A::NewGroup, "New layer group", Some((Key::G, "a")));
    add("Layers and drawings", A::GroupLayers, "Group selected layers", Some((Key::G, "c")));
    add("Layers and drawings", A::DuplicateLayers, "Duplicate selected layers", None);
    add("Layers and drawings", A::Parent, "Parent to the last selected layer", Some((Key::P, "c")));
    add("Layers and drawings", A::Unparent, "Unparent selected layers", Some((Key::P, "a")));
    add("Layers and drawings", A::LayerUp, "Select layer above", Some((Key::ArrowUp, "")));
    add("Layers and drawings", A::LayerDown, "Select layer below", Some((Key::ArrowDown, "")));
    add("Layers and drawings", A::NewDrawing, "New drawing", Some((Key::N, "s")));
    add("Layers and drawings", A::Duplicate, "Duplicate drawing", Some((Key::D, "")));
    add("Layers and drawings", A::RepeatFrames, "Repeat selected frames", Some((Key::D, "c")));
    add("Layers and drawings", A::SelectFrames, "Select all frames of the layer", Some((Key::A, "c")));
    add("Layers and drawings", A::Delete, "Delete selection", Some((Key::Delete, "")));
    add("Layers and drawings", A::DeleteBack, "Delete selection (second key)", Some((Key::Backspace, "")));
    add("Layers and drawings", A::Reverse, "Reverse frames", Some((Key::R, "cs")));
    add("Layers and drawings", A::Loop, "Loop selected frames", Some((Key::L, "")));
    add("File and edit", A::Undo, "Undo", Some((Key::Z, "c")));
    add("File and edit", A::Redo, "Redo", Some((Key::Z, "cs")));
    add("File and edit", A::Repeat, "Repeat the last operation", Some((Key::R, "c")));
    add("File and edit", A::New, "New scene", Some((Key::N, "c")));
    add("File and edit", A::Open, "Open", Some((Key::O, "c")));
    add("File and edit", A::Save, "Save", Some((Key::S, "c")));
    add("File and edit", A::SaveAs, "Save as", Some((Key::S, "cs")));
    add("File and edit", A::Export, "Export", Some((Key::E, "c")));
    add("File and edit", A::Preferences, "Preferences", Some((Key::Comma, "c")));
    add("View", A::Fit, "Fit view", Some((Key::Num0, "")));
    add("View", A::ResetRotation, "Reset view rotation", Some((Key::Space, "cs")));
    add("View", A::CameraView, "Camera view", Some((Key::C, "s")));
    add("View", A::FollowCamera, "Follow the camera", None);
    add("View", A::Onion, "Show onion skin", Some((Key::O, "s")));
    add("View", A::LightTable, "Light table", None);
    add("View", A::PegsBack, "Out of peg: back on pegs", Some((Key::P, "as")));
    add("View", A::PegsAlign, "Out of peg: align two drawings", None);
    add("View", A::PegsShow, "Out of peg: show the shifts", None);
    add("View", A::Effects, "Show effects", Some((Key::E, "s")));
    add("View", A::Grid, "Grid", Some((Key::G, "s")));
    add("View", A::Flip, "Flip view", Some((Key::H, "s")));
    add("View", A::ModeDraw, "Draw mode", Some((Key::F1, "")));
    add("View", A::ModeXsheet, "Xsheet mode", Some((Key::F2, "")));
    add("View", A::ModeAnimate, "Animate mode", Some((Key::F3, "")));
    add("View", A::ModeCompose, "Compose mode", Some((Key::F4, "")));
    add("Tools", A::BrushBigger, "Larger brush", Some((Key::CloseBracket, "")));
    add("Tools", A::BrushSmaller, "Smaller brush", Some((Key::OpenBracket, "")));
    let keys = [
        (Tool::Animate, Key::A, ""), (Tool::Select, Key::S, ""), (Tool::Brush, Key::B, ""), (Tool::Geometric, Key::G, ""), (Tool::Type, Key::Y, ""),
        (Tool::Fill, Key::F, ""), (Tool::PaintBrush, Key::P, ""), (Tool::Eraser, Key::E, ""), (Tool::StylePicker, Key::K, ""),
        (Tool::ControlPoint, Key::C, ""), (Tool::Pinch, Key::M, ""), (Tool::Skeleton, Key::V, ""), (Tool::Hook, Key::O, ""), (Tool::Hand, Key::H, ""),
        (Tool::Zoom, Key::Z, ""), (Tool::Tape, Key::T, "s"), (Tool::OutOfPeg, Key::P, "s"),
    ];
    for t in TOOLS {
        let name = if t == Tool::StylePicker { "Color Picker: active layer" } else { t.name() };
        add("Tools", A::Tool(t), name, keys.iter().find(|k| k.0 == t).map(|k| (k.1, k.2)));
        if t == Tool::StylePicker { add("Tools", A::PickImage, "Color Picker: image", Some((Key::R, ""))) }
    }
    v
}

impl Action {
    pub fn icon(self) -> &'static crate::icons::Icon {
        use crate::icon_data as ic;
        match self {
            A::Play => &ic::PLAY, A::NextFrame => &ic::FRAME_NEXT, A::PrevFrame => &ic::FRAME_PREV, A::FirstFrame => &ic::REW, A::LastFrame => &ic::FF, A::NextKey => &ic::NEXT_KEYFRAME, A::PrevKey => &ic::PREV_KEYFRAME,
            A::NewLayer => &ic::RENDERLAYERS, A::NewRasterLayer => &ic::IMAGE_DATA, A::NewVectorLayer => &ic::CURVE_BEZCURVE, A::NewToonzLayer => &ic::GREASEPENCIL, A::NewGroup => &ic::FILE_FOLDER, A::GroupLayers => &ic::FOLDER_REDIRECT, A::DuplicateLayers => &ic::DUPLICATE, A::Parent => &ic::LINKED, A::Unparent => &ic::UNLINKED,
            A::NewDrawing => &ic::FILE_NEW, A::Duplicate | A::RepeatFrames => &ic::DUPLICATE, A::SelectFrames => &ic::PREVIEW_RANGE, A::Delete | A::DeleteBack => &ic::TRASH, A::Reverse => &ic::ARROW_LEFTRIGHT, A::Loop => &ic::FILE_REFRESH, A::LayerUp => &ic::TRIA_UP, A::LayerDown => &ic::TRIA_DOWN,
            A::Undo => &ic::LOOP_BACK, A::Redo => &ic::LOOP_FORWARDS, A::Repeat => &ic::FILE_REFRESH, A::New => &ic::FILE_NEW, A::Open => &ic::FILE_FOLDER, A::Save | A::SaveAs => &ic::FILE_TICK, A::Export => &ic::EXPORT, A::Preferences => &ic::PREFERENCES,
            A::Fit => &ic::ZOOM_ALL, A::ResetRotation => &ic::LOOP_BACK, A::CameraView => &ic::VIEW_CAMERA, A::FollowCamera => &ic::OUTLINER_OB_CAMERA, A::Onion => &ic::ONIONSKIN_ON, A::LightTable => &ic::LIGHT, A::PegsBack => &ic::LOOP_BACK, A::PegsAlign => &ic::PIVOT_CURSOR, A::PegsShow => &ic::GHOST_ENABLED, A::Effects => &ic::SHADERFX, A::Grid => &ic::GRID, A::Flip => &ic::MOD_MIRROR, A::BrushBigger => &ic::ADD, A::BrushSmaller => &ic::REMOVE,
            A::ModeDraw => &ic::GREASEPENCIL, A::ModeXsheet => &ic::SPREADSHEET, A::ModeAnimate => &ic::GRAPH, A::ModeCompose => &ic::NODE_COMPOSITING,
            A::PickImage => Tool::StylePicker.info().0,
            A::Tool(t) => t.info().0,
        }
    }
    /// What it turns on is on, or it is the tool in hand.
    pub fn active(self, st: &Studio) -> bool {
        match self {
            A::Play => st.playing, A::CameraView => !st.view.outside, A::FollowCamera => st.view.camera_view, A::Onion => st.view.onion, A::LightTable => st.view.light_shown(), A::PegsAlign => st.view.pegs.align, A::PegsShow => !st.view.pegs.off && !st.view.pegs.shifts.is_empty(), A::Effects => st.view.fx, A::Grid => st.view.grid, A::Flip => st.view.flip,
            A::Tool(Tool::StylePicker) => st.shown_tool() == Tool::StylePicker && !st.opt.pick_image, A::PickImage => st.shown_tool() == Tool::StylePicker && st.opt.pick_image,
            A::Tool(t) => st.shown_tool() == t, _ => false,
        }
    }
}

/// Only differences from the defaults are stored; an empty text means "no shortcut".
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Keymap(BTreeMap<String, String>);
impl Keymap {
    pub fn get(&self, d: &Def) -> Option<Binding> {
        match self.0.get(&d.id) { Some(t) if t.is_empty() => None, Some(t) => Binding::parse(t).or(d.default), None => d.default }
    }
    pub fn custom(&self, d: &Def) -> bool { self.0.contains_key(&d.id) }
    /// Bind a command. Returns the name of the command that lost this shortcut, if any.
    pub fn set(&mut self, d: &Def, b: Option<Binding>) -> Option<String> {
        let mut lost = None;
        if let Some(b) = b {
            for o in all().iter().filter(|o| o.id != d.id) {
                if self.get(o) == Some(b) { self.0.insert(o.id.clone(), String::new()); lost = Some(o.name.clone()) }
            }
        }
        if b == d.default { self.0.remove(&d.id); } else { self.0.insert(d.id.clone(), b.map_or(String::new(), |b| b.text())); }
        lost
    }
    pub fn reset(&mut self, d: &Def) -> Option<String> { self.set(d, d.default) }
    pub fn clear(&mut self) { self.0.clear() }
}

/// First key pressed this frame, for rebinding. Escape cancels: `Some(None)`.
pub fn capture(ctx: &egui::Context) -> Option<Option<Binding>> {
    ctx.input_mut(|i| {
        let mut out = None;
        i.events.retain(|e| match e {
            Event::Key { key, pressed: true, modifiers: m, .. } if out.is_none() => {
                out = Some((*key != Key::Escape).then_some(Binding { key: *key, ctrl: m.command, shift: m.shift, alt: m.alt }));
                false
            }
            // egui turns these combinations into clipboard events: they cannot be rebound.
            _ => true,
        });
        out
    })
}

/// Space also pans the canvas while held, so a plain Space plays on release, if nothing was
/// dragged and it was only tapped.
#[derive(Default)]
pub struct Tap { since: Option<f64>, used: bool,
    /// The keys that put the view upright are held.
    upright: bool }
impl Tap {
    fn step(&mut self, ctx: &egui::Context) -> bool {
        ctx.input(|i| {
            let down = i.key_down(Key::Space);
            // Ctrl + Space turns the view, and with Shift puts it back: neither plays.
            let other = i.modifiers.ctrl || i.modifiers.command || i.modifiers.alt;
            match self.since {
                None if down => { self.since = Some(i.time); self.used = other || i.pointer.any_down(); false }
                Some(_) if down => { self.used |= other || i.pointer.any_down(); false }
                Some(t) => { let hit = !self.used && i.time - t < 0.4; self.since = None; hit }
                None => i.key_pressed(Key::Space) && !other && !i.pointer.any_down(),
            }
        })
    }
}

/// Run every command whose shortcut was pressed. Panels under the pointer consume theirs first.
/// Ctrl held with the brush in hand: the eraser, with its own brush and settings, until Ctrl is
/// let go. The interface goes on showing the brush (`Studio::shown_tool`).
/// Never in the middle of a stroke, and never when Ctrl starts a shortcut or a Ctrl + middle
/// zoom: those work as before.
fn ctrl_eraser(ctx: &egui::Context, st: &mut Studio, blocked: bool) {
    let (ctrl, other_key, any_button) = ctx.input(|i| (
        // Ctrl on Windows and Linux (⌘ on a Mac), as shortcuts read it.
        i.modifiers.command && !i.modifiers.alt && !i.modifiers.shift,
        i.keys_down.iter().next().is_some(),
        i.pointer.any_down(),
    ));
    let stroke = st.view.busy() || any_button;
    if st.ctrl_erase {
        if ctrl || stroke { return }
        st.ctrl_erase = false;
        if st.tool == Tool::Eraser { st.tool = Tool::Brush; st.settle_tool() }
        return;
    }
    if ctrl && !other_key && !stroke && !blocked && st.tool == Tool::Brush && Tool::Eraser.works_on(st.active_kind()) {
        st.tool = Tool::Eraser;
        st.settle_tool();
        st.ctrl_erase = true;
    }
}

pub fn handle(ctx: &egui::Context, st: &mut Studio, ws: &mut Workspace, tap: &mut Tap) {
    let blocked = ctx.wants_keyboard_input() || st.modal() || ws.capturing();
    ctrl_eraser(ctx, st, blocked);
    if blocked { *tap = Tap::default(); return }
    let tapped = tap.step(ctx);
    let defs = all();
    // A shortcut one has chosen comes before the default of another command, added since.
    let (own, given): (Vec<_>, Vec<_>) = defs.iter().partition(|d| st.prefs.keys.custom(d));
    let bound: Vec<(Action, Binding)> = own.into_iter().chain(given).filter_map(|d| Some((d.action, st.prefs.keys.get(d)?))).collect();
    let mut run = vec![];
    for (a, b) in &bound {
        if *b == Binding::new(Key::Space, "") { if tapped { run.push(*a) } }
    }
    ctx.input_mut(|i| i.events.retain(|e| {
        let Event::Key { key, pressed: true, repeat, modifiers, .. } = e else { return true };
        let Some((a, _)) = bound.iter().find(|(_, b)| b.matches(*key, modifiers) && *b != Binding::new(Key::Space, "")) else { return true };
        // Held keys only repeat for stepping and sizing.
        let steps = matches!(a, A::NextFrame | A::PrevFrame | A::NextKey | A::PrevKey | A::Undo | A::Redo | A::BrushBigger | A::BrushSmaller);
        if !repeat || steps { run.push(*a) }
        false
    }));
    // Ctrl + Space held turns the view: Shift pressed after them puts it upright just as well.
    let upright = bound.iter().any(|(a, b)| *a == A::ResetRotation && ctx.input(|i| i.key_down(b.key) && b.matches(b.key, &i.modifiers)));
    if upright && !tap.upright && !run.contains(&A::ResetRotation) { run.push(A::ResetRotation) }
    tap.upright = upright;
    for a in &run { perform(*a, st, ws) }
    // B or E held: moving the pointer left or right sizes the brush.
    let start = run.iter().find_map(|a| match a { A::Tool(t @ (Tool::Brush | Tool::Eraser)) => Some(*t), _ => None });
    if let (Some(t), true, Some(q)) = (start, st.view.hover && !ctx.input(|i| i.pointer.any_down()), ctx.input(|i| i.pointer.latest_pos())) {
        let key = bound.iter().find(|(a, _)| *a == A::Tool(t)).map(|b| b.1.key);
        if let Some(key) = key.filter(|_| st.tool == t) {
            st.sizing = Some(crate::app::Sizing { key, since: ctx.input(|i| i.time), on: false, moved: false, start: q, last: q.x, drag: crate::tools::SizeDrag::new(crate::canvas::tool_size(st)) });
        }
    }
}
/// How far the size moves for each point with B or E held.
pub fn held_speed(size: f32, px: f32) -> f32 { crate::tools::size_speed(size, 0.2, 2.0 / px.max(1e-4)) }
/// How long B or E is held before the pointer sets the size: a tap only picks the tool.
pub const SIZING_DELAY: f64 = 0.1;
/// Whether the keyboard itself says this key is up. The window can miss a release, and the size
/// then went on following the pointer after the key was let go.
fn really_up(key: Key) -> bool {
    #[cfg(all(windows, not(test)))]
    {
        // Letters and digits have their character as their code.
        if let [c @ (b'A'..=b'Z' | b'0'..=b'9')] = key.name().as_bytes() {
            return unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(*c as i32) } >= 0;
        }
    }
    let _ = key;
    false
}
/// Called every frame, before shortcuts: follows the pointer while the key stays down.
pub fn sizing(ctx: &egui::Context, st: &mut Studio) {
    let Some(z) = st.sizing.as_mut() else { return };
    let (down, q, press, now, dt) = ctx.input(|i| (i.key_down(z.key), i.pointer.latest_pos(), i.pointer.any_down(), i.time, i.unstable_dt));
    let up = down && really_up(z.key);
    // Forgotten here too, or the next press would pass for a repeat.
    if up { let k = z.key; ctx.input_mut(|i| { i.keys_down.remove(&k); }) }
    // Drawing ends it as well: a stroke never changes size on its way.
    if !down || up || press || ctx.wants_keyboard_input() {
        st.sizing = None;
        // The circle was drawn before this.
        ctx.request_repaint();
        return;
    }
    // Looked at again even if the pointer rests.
    ctx.request_repaint_after(std::time::Duration::from_millis(50));
    let Some(q) = q else { return };
    if !z.on {
        if now - z.since < SIZING_DELAY { return }
        // From here, not from where the key went down: what moved meanwhile does not count.
        (z.on, z.start, z.last) = (true, q, q.x);
    }
    // Horizontal only: right grows, left shrinks to 1 px; up and down change nothing. Each pixel
    // moved changes the circle's radius on screen by one, or by less for the small sizes, which
    // would be gone through in a few pixels when zoomed out.
    z.moved |= (q.x - z.start.x).abs() > 3.0;
    if !z.moved { return }
    let dx = q.x - std::mem::replace(&mut z.last, q.x);
    let px = st.view.px;
    let size = z.drag.step(dx, dt, |v| held_speed(v, px), &st.prefs.size_marks).max(1.0);
    crate::canvas::set_tool_size(st, size);
    let real = crate::canvas::tool_size(st);
    if let Some(z) = &mut st.sizing { z.drag.sync(real) }
    ctx.request_repaint();
}

pub fn perform(a: Action, st: &mut Studio, ws: &mut Workspace) {
    match a {
        A::Play => st.toggle_play(),
        A::NextFrame => { st.stop(); st.frame += 1 }
        A::PrevFrame => { st.stop(); st.frame = st.frame.saturating_sub(1) }
        A::FirstFrame => st.frame = st.project.play_range().0,
        A::LastFrame => st.frame = st.project.play_range().1,
        A::NextKey => st.jump(true),
        A::PrevKey => st.jump(false),
        A::NewLayer => { let k = st.prefs.layer_kind; repeat::add_layer(st, k) }
        A::NewRasterLayer => repeat::add_layer(st, LevelKind::Raster),
        A::NewVectorLayer => repeat::add_layer(st, LevelKind::Vector),
        A::NewToonzLayer => repeat::add_layer(st, LevelKind::Toonz),
        A::NewGroup => repeat::new_group(st, false),
        A::GroupLayers => repeat::new_group(st, true),
        A::NewDrawing => repeat::run(st, "New drawing", timeline::new_drawing),
        A::DuplicateLayers => repeat::run(st, "Duplicate layers", crate::layer_clip::duplicate),
        A::Parent => timeline::parent_key(st),
        A::Unparent => timeline::unparent_key(st),
        // With the pointer over the layer list, the layers themselves.
        A::Duplicate | A::RepeatFrames if st.sheet.over_layers => repeat::run(st, "Duplicate layers", crate::layer_clip::duplicate),
        A::Duplicate => repeat::run(st, "Duplicate drawing", timeline::duplicate),
        A::RepeatFrames => repeat::run(st, "Repeat frames", timeline::repeat_frames),
        A::SelectFrames => timeline::select_all(st),
        A::Delete | A::DeleteBack => timeline::delete_selection(st),
        A::Reverse => repeat::run(st, "Reverse frames", timeline::reverse),
        A::Loop => repeat::run(st, "Loop the selected frames", timeline::make_loop),
        A::LayerUp => { let c = st.col + 1; st.select_column(c) }
        A::LayerDown => { let c = st.col.saturating_sub(1); st.select_column(c) }
        A::Undo => st.undo(),
        A::Redo => st.redo(),
        A::Repeat => crate::repeat::again(st),
        A::New => st.new_scene(),
        A::Open => st.open(),
        A::Save => { st.save(false); }
        A::SaveAs => { st.save(true); }
        A::Export => st.ask_export(),
        A::Preferences => st.show_prefs = !st.show_prefs,
        A::Fit => { st.view.fit = true; st.view.rot = 0.0 }
        A::ResetRotation => st.view.upright(),
        // Only the inside of the frame, or what is around it too: the button of the viewport that has the same icon.
        A::CameraView => st.view.outside = !st.view.outside,
        // Seen only once the camera has moved.
        A::FollowCamera => st.view.camera_view = !st.view.camera_view,
        A::Onion => st.view.onion = !st.view.onion,
        A::LightTable => st.view.toggle_light(),
        A::PegsBack => st.view.pegs.back(),
        A::PegsAlign => crate::pegs::start_align(st),
        A::PegsShow => st.view.pegs.off = !st.view.pegs.off,
        A::Effects => st.view.fx = !st.view.fx,
        A::Grid => st.view.grid = !st.view.grid,
        A::Flip => st.view.flip = !st.view.flip,
        A::BrushBigger | A::BrushSmaller => {
            let k = if a == A::BrushBigger { 1.1 } else { 0.9 };
            let s = crate::canvas::tool_size(st);
            crate::canvas::set_tool_size(st, s * k);
        }
        A::ModeDraw => ws.focus(Editor::Timeline, st),
        A::ModeXsheet => ws.focus(Editor::Xsheet, st),
        A::ModeAnimate => ws.focus(Editor::Graph, st),
        A::ModeCompose => ws.focus(Editor::Nodes, st),
        A::PickImage => { st.opt.pick_image = true; st.set_tool(Tool::StylePicker) }
        A::Tool(t) => { if t == Tool::StylePicker { st.opt.pick_image = false } st.set_tool(t) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_mac_shows_its_own_key() {
        assert_eq!(on_mac("Paste  (Ctrl V)"), "Paste  (⌘ V)");
        assert_eq!(on_mac("upright  (Ctrl Shift Space)"), "upright  (Ctrl Shift Space)");
        assert_eq!(on_mac("Shift N"), "Shift N");
    }
    #[test]
    fn defaults_are_unique_and_survive_text() {
        let d = all();
        for (i, a) in d.iter().enumerate() {
            let Some(b) = a.default else { continue };
            assert_eq!(Binding::parse(&b.text()), Some(b), "{}", a.name);
            for c in &d[i + 1..] { assert_ne!(c.default, Some(b), "{} and {}", a.name, c.name) }
        }
        let find = |a| d.iter().find(|d| d.action == a).unwrap().default.unwrap().text();
        assert_eq!(find(A::Play), "Space");
        assert_eq!(find(A::Tool(Tool::Brush)), "B");
        assert_eq!(find(A::Tool(Tool::Eraser)), "E");
        assert_eq!(find(A::NewLayer), "Alt + N");
    }
    #[test]
    fn rebinding_steals_resets_and_persists() {
        let d = all();
        let get = |a| d.iter().find(|d| d.action == a).unwrap();
        let (brush, eraser) = (get(A::Tool(Tool::Brush)), get(A::Tool(Tool::Eraser)));
        let mut k = Keymap::default();
        assert_eq!(k.set(brush, eraser.default).as_deref(), Some("Eraser"));
        assert_eq!((k.get(brush), k.get(eraser)), (eraser.default, None));
        let k2: Keymap = serde_json::from_str(&serde_json::to_string(&k).unwrap()).unwrap();
        assert_eq!(k, k2);
        assert!(k.reset(eraser).is_some());
        assert_eq!((k.get(brush), k.get(eraser)), (None, eraser.default));
        k.clear();
        assert_eq!(k.get(brush), brush.default);
    }
}

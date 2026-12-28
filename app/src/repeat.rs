//! Ctrl + R: the last operation once more, on what is selected now, at the playhead.
//!
//! Every command that changes the scene goes through `run` (or `first`, or `did` for what is done
//! by hand on the canvas), which remembers how to do it again. Settings set with a slider, views
//! and selections are not operations: they leave the last one as it is.
use crate::app::Studio;
use crate::curve::Channel;
use crate::model::{LevelKind, POS_X, POS_Y, ROT, SCALE_X, SCALE_Y, SHEAR_X, SHEAR_Y};
use std::rc::Rc;

type Do = Rc<dyn Fn(&mut Studio)>;
#[derive(Default)]
pub struct State {
    last: Option<(String, Do)>,
    /// An operation is running: those it is made of are not operations of their own.
    inside: bool,
}

/// "Paste  (Ctrl V)", "Loop selected frames…": the name alone.
fn plain(name: &str) -> String { name.split('(').next().unwrap_or(name).trim().trim_end_matches('…').to_string() }

/// Run an operation, and remember it if it changed something.
pub fn run(st: &mut Studio, name: &str, f: impl Fn(&mut Studio) + 'static) {
    let f = Rc::new(f);
    let g = f.clone();
    first(st, name, move |st| g(st), move |st| f(st));
}
/// The same for an operation that is not done again quite as it was the first time.
pub fn first(st: &mut Studio, name: &str, now: impl FnOnce(&mut Studio), again: impl Fn(&mut Studio) + 'static) {
    if st.again.inside { return now(st) }
    if changed(st, now) { did(st, name, again) }
}
/// Something was just done by hand: how to do it again.
pub fn did(st: &mut Studio, name: &str, again: impl Fn(&mut Studio) + 'static) {
    if !st.again.inside { st.again.last = Some((plain(name), Rc::new(again))) }
}
/// Whether this changed the scene, or lifted, put down or deleted selected pixels.
fn changed(st: &mut Studio, f: impl FnOnce(&mut Studio)) -> bool {
    let (before, float) = (st.project.clone(), float(st));
    st.again.inside = true;
    f(st);
    st.again.inside = false;
    st.project != before || self::float(st) != float
}
/// Where the lifted pixels are: they are not in the scene until they are put down.
fn float(st: &Studio) -> Option<[f32; 6]> { st.view.float.as_ref().map(|f| f.2.m.0) }

pub fn name(st: &Studio) -> Option<&str> { st.again.last.as_ref().map(|l| l.0.as_str()) }

/// Ctrl + R.
pub fn again(st: &mut Studio) {
    // Not in the middle of a stroke, of a transform or of a text.
    if st.view.gesture() { return }
    let Some((name, f)) = st.again.last.clone() else { st.status = "Nothing to repeat yet".into(); return };
    st.status.clear();
    let done = changed(st, |st| f(st));
    // What the operation says itself, about why it could not be done for instance, comes first.
    if st.status.is_empty() { st.status = if done { format!("Repeated: {name}") } else { format!("{name}: nothing to change here") } }
}

// ---------------------------------------------------------------- shared by several menus

pub fn add_layer(st: &mut Studio, k: LevelKind) { run(st, "New layer", move |st| st.add_layer(k)) }
pub fn new_group(st: &mut Studio, around: bool) { run(st, if around { "Group layers" } else { "New layer group" }, move |st| st.new_group(around)) }

// ---------------------------------------------------------------- transforms of a layer

#[derive(Clone, Copy, Debug, PartialEq)]
enum By { Add(f32), Times(f32) }
/// By how much each value of an object changed at a frame.
fn change(before: &[Channel], after: &[Channel], f: f32) -> Vec<(usize, By)> {
    [POS_X, POS_Y, ROT, SCALE_X, SCALE_Y, SHEAR_X, SHEAR_Y].into_iter().filter_map(|c| {
        let (a, b) = (before.get(c)?.base(f), after.get(c)?.base(f));
        if (b - a).abs() < 1e-4 { return None }
        Some((c, if matches!(c, SCALE_X | SCALE_Y) && a.abs() > 1e-3 { By::Times(b / a) } else { By::Add(b - a) }))
    }).collect()
}
/// The active layer was moved, turned or scaled on the canvas: again is as much once more, for
/// the layer active then, from where it is at the playhead.
pub fn transformed(st: &mut Studio, obj: u32, before: &[Channel]) {
    let f = st.frame as f32;
    let Some(o) = st.project.object(obj) else { return };
    let by = change(before, &o.channels, f);
    let Some((c, _)) = by.first() else { return };
    let name = match *c { POS_X | POS_Y => "Move", ROT => "Rotate", SCALE_X | SCALE_Y => "Scale", _ => "Shear" };
    did(st, name, move |st| {
        if st.opt.global_key && st.prefs.auto_key { crate::canvas::key_all(st) }
        let (f, auto, id) = (st.frame as f32, st.prefs.auto_key, st.obj);
        let Some(o) = st.project.object_mut(id) else { return };
        for (c, by) in &by {
            let c = &mut o.channels[*c];
            let v = c.base(f);
            c.put(f, match by { By::Add(d) => v + d, By::Times(k) => v * k }, auto);
        }
    });
}

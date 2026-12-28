//! Pop-up menus with Blender-style flyouts: a row with a submenu opens it as its own card to the
//! side on hover, rather than inline or over the menu. A short grace lets the pointer cross
//! other rows on its way into the open flyout without closing it.
use crate::{icons, theme};
use eframe::egui::{self, pos2, vec2, Id, Order, Pos2, Rect, Ui};

/// How long the pointer may head for an open flyout over other rows before they take over.
const GRACE: f64 = 0.3;
/// Corner radius of a row's hover and selection pill.
pub const ROW: f32 = 6.0;

#[derive(Clone, Default)]
struct Fly {
    /// The flyout shown, and a row waiting for the grace to run out before it opens instead.
    open: Option<Id>,
    wait: Option<(Id, f64)>,
    /// Where the open flyout was last drawn.
    child: Option<Rect>,
    /// A flyout row under the pointer this frame.
    hovered: bool,
    /// Something chosen: the whole menu closes.
    close: bool,
}

fn current(ctx: &egui::Context) -> Id { ctx.data(|d| d.get_temp::<Id>(Id::new("popup-root"))).unwrap_or(Id::NULL) }
fn get(ctx: &egui::Context, root: Id) -> Fly { ctx.data(|d| d.get_temp::<Fly>(root.with("fly"))).unwrap_or_default() }
fn put(ctx: &egui::Context, root: Id, f: Fly) { ctx.data_mut(|d| d.insert_temp(root.with("fly"), f)) }

/// Switch the open flyout to `target`, unless the pointer is heading right into the open one:
/// then only once the grace has run out.
fn settle(ctx: &egui::Context, f: &mut Fly, target: Option<Id>) {
    if f.open == target { f.wait = None; return }
    let (now, vel) = ctx.input(|i| (i.time, i.pointer.velocity()));
    let heading = f.open.is_some() && f.child.is_some() && vel.x > 20.0;
    let key = target.unwrap_or(Id::NULL);
    match f.wait {
        Some((k, t)) if k == key => if !heading || now - t > GRACE { f.open = target; f.wait = None } else { ctx.request_repaint() },
        _ => if heading { f.wait = Some((key, now)); ctx.request_repaint() } else { f.open = target; f.wait = None },
    }
}

/// Start drawing the menu `root`: the flyout rows drawn next belong to it.
pub fn begin(ctx: &egui::Context, root: Id) {
    ctx.data_mut(|d| d.insert_temp(Id::new("popup-root"), root));
    let mut f = get(ctx, root);
    f.hovered = false;
    put(ctx, root, f);
}
/// Finish a frame of the menu `root`, drawn in `menu`. A plain row under the pointer closes the
/// open flyout (after the grace). Returns whether the menu should close: something was chosen,
/// or a press landed outside the menu and its flyout.
pub fn end(ctx: &egui::Context, root: Id, menu: Rect) -> bool {
    let mut f = get(ctx, root);
    let pos = ctx.input(|i| i.pointer.hover_pos());
    if !f.hovered && pos.is_some_and(|p| menu.contains(p)) { settle(ctx, &mut f, None) }
    let inside = |p: Pos2| menu.contains(p) || (f.open.is_some() && f.child.is_some_and(|c| c.contains(p)));
    let outside = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !inside(p)));
    let close = f.close || outside;
    if f.open.is_none() { f.child = None }
    put(ctx, root, if close { Fly::default() } else { f });
    close
}
/// Close the menu this row belongs to, after choosing something in it.
pub fn close(ui: &mut Ui) {
    ui.close_menu();
    let root = current(ui.ctx());
    let mut f = get(ui.ctx(), root);
    f.close = true;
    put(ui.ctx(), root, f);
}

/// The card behind a menu or a flyout: rounded, with a quiet neutral border.
pub fn frame(ui: &Ui) -> egui::Frame {
    egui::Frame::menu(ui.style()).fill(theme::panel()).stroke(egui::Stroke::new(1.0_f32, theme::rule())).rounding(10.0).inner_margin(6.0)
}
/// Rows of a menu: one height and padding for actions and submenus alike, no frame until the
/// pointer is over them, then a rounded pill; dividers in a dark neutral.
pub fn style(ui: &mut Ui) {
    let s = ui.style_mut();
    s.spacing.button_padding = vec2(8.0, 4.0);
    s.spacing.interact_size.y = 24.0;
    s.spacing.item_spacing.y = 2.0;
    let v = &mut s.visuals;
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, theme::rule());
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.rounding = egui::Rounding::same(6.0);
        w.bg_stroke = egui::Stroke::NONE;
        w.expansion = 0.0;
    }
    v.widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
    v.widgets.inactive.bg_fill = egui::Color32::TRANSPARENT;
    v.widgets.hovered.weak_bg_fill = theme::hover();
    v.widgets.active.weak_bg_fill = theme::mix(theme::hover(), theme::strong(), 0.08);
    v.widgets.open.weak_bg_fill = theme::hover();
    // The open submenu, and the current choice, as a pill with a hint of the accent.
    v.selection.bg_fill = theme::mix(theme::hover(), theme::accent(), 0.35);
    v.selection.stroke = egui::Stroke::new(1.0_f32, theme::text());
}
/// A right-pointing chevron, painted, at the right end of a row.
fn chevron(p: &egui::Painter, row: Rect, color: egui::Color32) {
    let c = pos2(row.right() - 10.0, row.center().y);
    p.add(egui::Shape::line(vec![c + vec2(-2.0, -4.0), c + vec2(2.0, 0.0), c + vec2(-2.0, 4.0)], egui::Stroke::new(1.5_f32, color)));
}

/// A menu row that opens `f` as a card to its right (to its left when there is no room) on hover.
pub fn flyout(ui: &mut Ui, icon: &icons::Icon, text: &str, f: impl FnOnce(&mut Ui)) {
    let ctx = ui.ctx().clone();
    let root = current(&ctx);
    let id = root.with(("flyout", text));
    let mut fl = get(&ctx, root);
    // As wide as the menu, which has no fixed width: never the whole width left on screen.
    let w = ui.min_rect().width().max(150.0);
    // Room on the right for the chevron.
    let label = format!("{text}      ");
    let b = icons::button(ui, icon, &label).rounding(ROW).selected(fl.open == Some(id)).min_size(vec2(w, 0.0));
    let resp = ui.add(b);
    chevron(ui.painter(), resp.rect, if resp.hovered() || fl.open == Some(id) { theme::text() } else { theme::soft() });
    if resp.hovered() { fl.hovered = true; settle(&ctx, &mut fl, Some(id)) }
    if resp.clicked() { fl.open = Some(id); fl.wait = None }
    put(&ctx, root, fl.clone());
    if fl.open != Some(id) { return }
    let screen = ctx.screen_rect();
    let cw = fl.child.map_or(180.0, |r| r.width());
    let gap = 6.0;
    let x = if resp.rect.right() + gap + cw <= screen.right() { resp.rect.right() + gap } else { resp.rect.left() - gap - cw };
    let a = egui::Area::new(id.with("card")).order(Order::Foreground).fixed_pos(pos2(x, resp.rect.top() - 6.0)).constrain(true).show(&ctx, |ui| {
        frame(ui).show(ui, |ui| {
            style(ui);
            ui.set_min_width(150.0);
            // Rows the width of the card, as in Blender: the whole row answers the pointer.
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), f);
        });
    });
    ctx.move_to_top(a.response.layer_id);
    let mut after = get(&ctx, root);
    after.child = Some(a.response.rect);
    put(&ctx, root, after);
}

/// Open the pop-up menu `root` at `at`.
pub fn open(ctx: &egui::Context, root: Id, at: Pos2) {
    ctx.data_mut(|d| d.insert_temp(root.with("at"), at));
    put(ctx, root, Fly::default());
}
#[cfg(test)]
pub fn is_open(ctx: &egui::Context, root: Id) -> bool { ctx.data(|d| d.get_temp::<Pos2>(root.with("at"))).is_some() }
/// Draw the pop-up menu `root` while it is open.
pub fn show(ctx: &egui::Context, root: Id, f: impl FnOnce(&mut Ui)) {
    let Some(at) = ctx.data(|d| d.get_temp::<Pos2>(root.with("at"))) else { return };
    begin(ctx, root);
    let a = egui::Area::new(root.with("menu")).order(Order::Foreground).fixed_pos(at).constrain(true).show(ctx, |ui| {
        frame(ui).show(ui, |ui| {
            style(ui);
            ui.set_min_width(200.0);
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), f);
        });
    });
    if end(ctx, root, a.response.rect) || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        ctx.data_mut(|d| d.remove::<Pos2>(root.with("at")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, PointerButton, RawInput};
    fn input(t: f64, events: Vec<Event>) -> RawInput {
        RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))), time: Some(t), events, ..Default::default() }
    }
    #[test]
    fn flyouts_open_to_the_side_on_hover_and_choosing_closes_the_menu() {
        let ctx = egui::Context::default();
        let root = Id::new("test-menu");
        let mut chosen = None;
        let mut t = 0.0;
        let mut frame = |ctx: &egui::Context, ev: Vec<Event>, chosen: &mut Option<&'static str>| {
            t += 0.016;
            let _ = ctx.run(input(t, ev), |ctx| {
                if t < 0.02 { open(ctx, root, pos2(100.0, 100.0)) }
                show(ctx, root, |ui| {
                    let _ = ui.button("Plain row");
                    flyout(ui, &crate::icon_data::IPO_BEZIER, "Interpolation", |ui| for n in ["Constant", "Linear", "Bezier"] {
                        if ui.button(n).clicked() { *chosen = Some(n); close(ui) }
                    });
                });
            });
        };
        frame(&ctx, vec![], &mut chosen);
        frame(&ctx, vec![], &mut chosen);
        let menu = ctx.memory(|m| m.area_rect(root.with("menu"))).unwrap();
        // The flyout row is the second one.
        let row = pos2(menu.center().x, menu.min.y + 6.0 + 30.0);
        for _ in 0..3 { frame(&ctx, vec![Event::PointerMoved(row)], &mut chosen) }
        let id = root.with(("flyout", "Interpolation"));
        let card = ctx.memory(|m| m.area_rect(id.with("card"))).expect("the flyout opens on hover");
        assert!(card.min.x >= menu.max.x - 1.0, "to the right of the menu, not over it: {menu:?} {card:?}");
        // Choose in the flyout: the whole menu closes.
        let item = pos2(card.center().x, card.min.y + 14.0);
        frame(&ctx, vec![Event::PointerMoved(item)], &mut chosen);
        for pressed in [true, false] { frame(&ctx, vec![Event::PointerButton { pos: item, button: PointerButton::Primary, pressed, modifiers: Default::default() }], &mut chosen) }
        assert_eq!(chosen, Some("Constant"));
        assert!(!is_open(&ctx, root), "choosing closes the menu");
    }
    #[test]
    fn hovered_rows_are_rounded_pills() {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let root = Id::new("pill-menu");
        let mut shapes = vec![];
        for (i, ev) in [vec![], vec![], vec![Event::PointerMoved(pos2(150.0, 112.0))], vec![Event::PointerMoved(pos2(150.0, 113.0))]].into_iter().enumerate() {
            let out = ctx.run(input(i as f64 * 0.016 + 0.001, ev), |ctx| {
                if i == 0 { open(ctx, root, pos2(100.0, 100.0)) }
                show(ctx, root, |ui| {
                    let _ = icons::labeled(ui, &crate::icon_data::KEY_HLT, "Insert keyframe");
                    let _ = ui.add(egui::Button::new("Step 2").rounding(ROW).selected(true));
                    flyout(ui, &crate::icon_data::IPO_BEZIER, "Interpolation", |ui| { let _ = ui.button("Linear"); });
                });
            });
            shapes = out.shapes;
        }
        // Row backgrounds: as wide as the menu, filled (the menu fades in, so by any amount).
        let pills: Vec<_> = shapes.iter().filter_map(|c| match &c.shape { egui::Shape::Rect(r) if r.rect.width() > 150.0 && r.rect.height() < 40.0 && r.fill.a() > 0 => Some(r.clone()), _ => None }).collect();
        assert!(pills.len() >= 2, "the hovered row and the chosen one");
        for r in pills { assert!(r.rounding.nw >= 5.0 && r.rounding.se >= 5.0, "rounded: {:?}", r.rounding) }
    }
}

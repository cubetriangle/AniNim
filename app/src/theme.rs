//! The look of the interface: its themes and its highlight colour.
use eframe::egui::{self, Color32, FontFamily, FontId, Margin, Rounding, Stroke, TextStyle};

use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};

/// The themes, in the order of the preferences.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Theme { #[default] Dark, Light, Darker }
impl Theme {
    pub const ALL: [Theme; 3] = [Theme::Dark, Theme::Light, Theme::Darker];
    fn colors(self) -> &'static Colors { &COLORS[self as usize] }
}
const fn g(v: u8) -> Color32 { Color32::from_gray(v) }
/// Every neutral of the interface.
struct Colors {
    canvas: Color32, dot: Color32, panel: Color32, card: Color32, sunk: Color32,
    frames: Color32, layers: Color32, layer: Color32,
    edge: Color32, outline: Color32, widget: Color32, hover: Color32, empty: Color32,
    text: Color32, soft: Color32, dim: Color32, off: Color32, strong: Color32, select: Color32,
    faint: Color32, icon: Color32, rule: Color32, tick: Color32, row: Color32, beat: Color32,
}
/// In the order of `Theme`.
static COLORS: [Colors; 3] = [
    Colors {
        canvas: g(0x1b), dot: g(0x33), panel: g(0x28), card: g(0x31), sunk: g(0x1e),
        frames: g(0x1f), layers: g(0x38), layer: g(0x44),
        edge: g(0x34), outline: g(0x46), widget: g(0x3d), hover: g(0x4b), empty: g(0x86),
        text: g(0xe6), soft: g(0xc4), dim: g(0x94), off: g(0x5a), strong: Color32::WHITE, select: Color32::from_rgb(0xff, 0xa8, 0x3c),
        faint: g(0x2d), icon: g(0xdc), rule: g(0x3a), tick: g(0x31), row: g(0x3c), beat: g(0x40),
    },
    Colors {
        canvas: g(0xcb), dot: g(0xb8), panel: g(0xee), card: g(0xf9), sunk: g(0xe2),
        frames: g(0xe6), layers: g(0xdc), layer: g(0xf4),
        edge: g(0xdd), outline: g(0xc2), widget: g(0xe1), hover: g(0xd2), empty: g(0x86),
        text: g(0x26), soft: g(0x44), dim: g(0x64), off: g(0xa8), strong: g(0x0c), select: Color32::from_rgb(0xc8, 0x66, 0x00),
        faint: g(0xe8), icon: g(0x3a), rule: g(0xd6), tick: g(0xd8), row: g(0xcc), beat: g(0xc2),
    },
    Colors {
        canvas: g(0x0b), dot: g(0x20), panel: g(0x15), card: g(0x1d), sunk: g(0x0d),
        frames: g(0x0f), layers: g(0x20), layer: g(0x2b),
        edge: g(0x23), outline: g(0x34), widget: g(0x29), hover: g(0x37), empty: g(0x78),
        text: g(0xdc), soft: g(0xb8), dim: g(0x88), off: g(0x4c), strong: Color32::WHITE, select: Color32::from_rgb(0xff, 0xa8, 0x3c),
        faint: g(0x19), icon: g(0xd0), rule: g(0x2a), tick: g(0x20), row: g(0x2a), beat: g(0x30),
    },
];
static THEME: AtomicU8 = AtomicU8::new(0);
fn now() -> &'static Colors { &COLORS[THEME.load(Ordering::Relaxed) as usize % COLORS.len()] }
pub fn light() -> bool { THEME.load(Ordering::Relaxed) == Theme::Light as u8 }

pub fn canvas() -> Color32 { now().canvas }
pub fn dot() -> Color32 { now().dot }
pub fn panel() -> Color32 { now().panel }
pub fn card() -> Color32 { now().card }
pub fn sunk() -> Color32 { now().sunk }
/// Frames area of the timeline, and the layers section beside it.
pub fn frames() -> Color32 { now().frames }
pub fn layers() -> Color32 { now().layers }
pub fn layer() -> Color32 { now().layer }
pub fn edge() -> Color32 { now().edge }
pub fn outline() -> Color32 { now().outline }
pub fn widget() -> Color32 { now().widget }
pub fn hover() -> Color32 { now().hover }
/// Outline of a box that is not ticked.
pub fn empty() -> Color32 { now().empty }
pub fn text() -> Color32 { now().text }
pub fn soft() -> Color32 { now().soft }
pub fn dim() -> Color32 { now().dim }
pub fn off() -> Color32 { now().off }
/// The ink that stands out the most: titles, and what the pointer is on.
pub fn strong() -> Color32 { now().strong }
pub fn select() -> Color32 { now().select }
/// A value tried on an animated property, without a keyframe.
pub fn held() -> Color32 { pick([0xf5, 0x86, 0xc0], [0xbe, 0x2c, 0x80]) }
/// Icons of the panels.
pub fn icon() -> Color32 { now().icon }
/// Border and dividers of the menus.
pub fn rule() -> Color32 { now().rule }
/// Lines of the timeline: one per frame, between two layers, every 6 frames.
pub fn tick() -> Color32 { now().tick }
pub fn row() -> Color32 { now().row }
pub fn beat() -> Color32 { now().beat }
/// A faint line over anything: the strongest ink at a low alpha.
pub fn veil(alpha: u8) -> Color32 { match THEME.load(Ordering::Relaxed) { 1 => Color32::from_black_alpha(alpha), 2 => Color32::from_white_alpha(alpha / 2), _ => Color32::from_white_alpha(alpha) } }
/// The highlight colour laid over things that must stay visible through it, as a selection does.
pub fn wash(alpha: u8) -> Color32 { let a = accent(); if light() { a.gamma_multiply(alpha as f32 / 150.0) } else { Color32::from_rgba_unmultiplied(a.r(), a.g(), a.b(), alpha) } }
/// An icon that cannot be used. Opaque on the light theme, where egui's own fading would whiten it.
pub fn faded() -> Color32 { if light() { mix(dim(), panel(), 0.5) } else { dim().gamma_multiply(0.5) } }
/// Text over a surface that is in the highlight colour when `on`.
pub fn over(on: bool) -> Color32 { if on && light() { on_accent() } else { text() } }
/// A coloured ink made for dark surfaces, deep enough to read on the light ones.
pub fn tone(c: Color32) -> Color32 { if light() { deep(c) } else { c } }
fn deep(c: Color32) -> Color32 {
    let l = c.r() as f32 * 0.3 + c.g() as f32 * 0.59 + c.b() as f32 * 0.11;
    mix(c, Color32::BLACK, (1.0 - 105.0 / l.max(1.0)).clamp(0.0, 1.0))
}
/// A coloured surface: one for the dark themes, one for the light one.
pub fn pick(dark: [u8; 3], light_one: [u8; 3]) -> Color32 { rgb(if light() { light_one } else { dark }) }
/// Tint of the pictures of brush strokes, which are nearly white; `on` the highlight colour or not.
pub fn stroke(on: bool) -> Color32 { if light() && !(on && on_accent() == Color32::WHITE) { g(0x38) } else { Color32::WHITE } }
/// The font of the interface.
pub const INTER: &[u8] = include_bytes!("../assets/fonts/Inter.ttf");
pub const DEFAULT_ACCENT: [u8; 3] = [0x3f, 0x8f, 0x86];

/// Highlight colour chosen in the preferences.
static ACCENT: AtomicU32 = AtomicU32::new(0x3f8f86);
pub fn accent() -> Color32 { let v = ACCENT.load(Ordering::Relaxed); Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8) }
pub fn accent_hot() -> Color32 { mix(accent(), strong(), 0.18) }
/// Text and icons on the highlight stay readable whatever colour was picked.
pub fn on_accent() -> Color32 {
    let c = accent();
    if c.r() as f32 * 0.3 + c.g() as f32 * 0.59 + c.b() as f32 * 0.11 > 165.0 { Color32::from_gray(0x16) } else { Color32::WHITE }
}
/// Opaque blend: surfaces never let what is behind them show through.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t + 0.5) as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}
pub fn set_accent(ctx: &egui::Context, c: [u8; 3]) {
    ACCENT.store((c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32, Ordering::Relaxed);
    if ctx.style().visuals.selection.bg_fill != accent() { ctx.style_mut(|s| paint_accent(&mut s.visuals)) }
}
fn paint_accent(v: &mut egui::Visuals) {
    v.selection.bg_fill = accent();
    v.selection.stroke = Stroke::new(1.0_f32, on_accent());
    let a = &mut v.widgets.active;
    (a.bg_fill, a.weak_bg_fill) = (accent(), accent());
    a.fg_stroke = Stroke::new(1.0_f32, on_accent());
    a.bg_stroke = Stroke::new(1.0_f32, accent());
    v.hyperlink_color = accent_hot();
}

/// Change theme, for the whole interface at once.
pub fn set_theme(ctx: &egui::Context, to: Theme) {
    if THEME.swap(to as u8, Ordering::Relaxed) == to as u8 { return }
    paint(ctx);
    // The title bar of the window goes light with it; otherwise it stays as Windows wants it.
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(if light() { egui::SystemTheme::Light } else { egui::SystemTheme::SystemDefault }));
}
pub fn apply(ctx: &egui::Context) {
    let mut f = egui::FontDefinitions::default();
    f.font_data.insert("inter".into(), egui::FontData::from_static(INTER));
    if let Some(l) = f.families.get_mut(&FontFamily::Proportional) { l.insert(0, "inter".into()) }
    ctx.set_fonts(f);
    paint(ctx);
}
/// The style of egui's own controls, in the colours of the theme.
fn paint(ctx: &egui::Context) {
    ctx.set_theme(if light() { egui::Theme::Light } else { egui::Theme::Dark });
    let mut s = (*ctx.style()).clone();
    let font = |x| FontId::new(x, FontFamily::Proportional);
    s.text_styles = [
        (TextStyle::Small, font(11.0)), (TextStyle::Body, font(12.5)), (TextStyle::Button, font(12.5)),
        (TextStyle::Heading, font(14.5)), (TextStyle::Monospace, FontId::new(12.0, FontFamily::Monospace)),
    ].into();
    s.spacing.item_spacing = egui::vec2(6.0, 5.0);
    s.spacing.button_padding = egui::vec2(8.0, 3.0);
    s.spacing.menu_margin = Margin::same(6.0);
    s.spacing.window_margin = Margin::same(12.0);
    s.spacing.interact_size = egui::vec2(40.0, 24.0);
    s.spacing.icon_width = 16.0;
    s.spacing.icon_width_inner = 9.0;
    s.spacing.icon_spacing = 6.0;
    s.spacing.combo_width = 84.0;
    s.spacing.scroll = egui::style::ScrollStyle { bar_width: 7.0, ..egui::style::ScrollStyle::thin() };
    let v = &mut s.visuals;
    v.panel_fill = panel();
    v.window_fill = panel();
    v.window_stroke = Stroke::new(1.0_f32, edge());
    v.window_shadow = egui::Shadow::NONE;
    v.popup_shadow = v.window_shadow;
    v.window_rounding = Rounding::same(16.0);
    v.menu_rounding = Rounding::same(14.0);
    v.extreme_bg_color = sunk();
    v.faint_bg_color = now().faint;
    v.slider_trailing_fill = true;
    let r = Rounding::same(8.0);
    let w = &mut v.widgets;
    for (x, fill, line, fg) in [
        (&mut w.noninteractive, panel(), outline(), text()),
        (&mut w.inactive, widget(), widget(), text()),
        (&mut w.hovered, hover(), hover(), strong()),
        (&mut w.active, accent(), accent(), strong()),
        (&mut w.open, hover(), hover(), strong()),
    ] {
        x.bg_fill = fill;
        x.weak_bg_fill = fill;
        x.fg_stroke = Stroke::new(1.0_f32, fg);
        x.bg_stroke = Stroke::new(1.0_f32, line);
        x.rounding = r;
        x.expansion = 0.0;
    }
    paint_accent(v);
    ctx.set_style(s);
}

pub fn rgb(c: [u8; 3]) -> Color32 { Color32::from_rgb(c[0], c[1], c[2]) }

#[cfg(test)]
mod tests {
    use super::*;
    /// Contrast between two colours, as the accessibility rules (WCAG) count it.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let l = |c: Color32| { let r = egui::Rgba::from(c); 0.2126 * r.r() + 0.7152 * r.g() + 0.0722 * r.b() + 0.05 };
        (l(a) / l(b)).max(l(b) / l(a))
    }
    #[test]
    fn every_theme_is_readable() {
        for t in Theme::ALL {
            let c = t.colors();
            for (name, on) in [("panel", c.panel), ("card", c.card), ("sunk", c.sunk), ("widget", c.widget), ("layer", c.layer), ("hover", c.hover), ("frames", c.frames)] {
                for (ink, v, least) in [("text", c.text, 6.0), ("strong", c.strong, 7.0), ("soft", c.soft, 4.5), ("dim", c.dim, 2.8), ("select", c.select, 2.4)] {
                    assert!(contrast(v, on) >= least, "{t:?}: {ink} on {name}: {}", contrast(v, on));
                }
            }
            for (a, b) in [(c.panel, c.canvas), (c.card, c.panel), (c.widget, c.card), (c.hover, c.widget), (c.layer, c.layers), (c.tick, c.frames), (c.beat, c.tick), (c.dot, c.canvas)] { assert_ne!(a, b, "{t:?}") }
        }
    }
    #[test]
    fn inks_made_for_the_dark_themes_read_on_the_light_one() {
        for c in [[0xf0, 0x80, 0x70], [0xd8, 0xa8, 0x5c], [0x8f, 0xc4, 0xe6], [0xe6, 0xc0, 0x7c], [0x98, 0xd6, 0xa2], [0xd9, 0xc0, 0xff]] {
            assert!(contrast(deep(rgb(c)), Theme::Light.colors().layer) >= 4.0, "{c:?}: {}", contrast(deep(rgb(c)), Theme::Light.colors().layer));
        }
        assert_eq!(deep(Color32::from_gray(20)), Color32::from_gray(20), "dark inks stay as they are");
    }
}

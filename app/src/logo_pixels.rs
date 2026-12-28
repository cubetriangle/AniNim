//! The app's pictures, shared by the app and by `build.rs` (which makes the executable's icons
//! from them): only resvg and tiny-skia here.
//!
//! - the logo, shown inside the app (splash screen, About);
//! - the app icon, in colour: the executable, the window and the taskbar;
//! - the file icon, in black and white: scenes saved by the app.
use tiny_skia::{Pixmap, Transform};

const SVG: &[u8] = include_bytes!("../assets/logo.svg");
const APP_ICON: &[u8] = include_bytes!("../assets/app_icon.svg");
#[cfg_attr(not(test), allow(dead_code))]
const FILE_ICON: &[u8] = include_bytes!("../assets/file_icon.svg");

/// An SVG drawn whole in a square of `px` pixels.
fn picture(svg: &[u8], px: u32) -> Option<Pixmap> {
    let tree = resvg::usvg::Tree::from_data(svg, &Default::default()).ok()?;
    let mut pm = Pixmap::new(px, px)?;
    let k = px as f32 / tree.size().width().max(tree.size().height());
    resvg::render(&tree, Transform::from_scale(k, k), &mut pm.as_mut());
    Some(pm)
}
/// The colour icon of the executable, with its corners rounded like the logo's.
pub fn app_icon(px: u32) -> Option<Pixmap> { rounded(picture(APP_ICON, px)?) }
/// The black and white icon of scene files (drawn into the executable by `build.rs`).
#[cfg_attr(not(test), allow(dead_code))]
pub fn file_icon(px: u32) -> Option<Pixmap> { picture(FILE_ICON, px) }

/// The whole logo in a square of `px` pixels, with its corners rounded.
pub fn render(px: u32) -> Option<Pixmap> { rounded(picture(SVG, px)?) }

/// Share of the side taken by each corner's radius.
pub const CORNER: f32 = 0.22;
/// The square with its corners rounded, antialiased.
fn rounded(pm: Pixmap) -> Option<Pixmap> { cut(pm, CORNER) }
/// The logo with corners of another radius, a part of its side.
#[allow(dead_code)]
pub fn render_with_corner(px: u32, corner: f32) -> Option<Pixmap> { cut(picture(SVG, px)?, corner) }
fn cut(mut pm: Pixmap, corner: f32) -> Option<Pixmap> {
    let px = pm.width();
    let (n, r) = (px as f32, px as f32 * corner);
    let mut b = tiny_skia::PathBuilder::new();
    b.move_to(r, 0.0);
    let q = r * 0.447_715_2;
    for (x, y, c, d, ex, ey) in [
        (n - r, 0.0, (n - q, 0.0), (n, q), n, r), (n, n - r, (n, n - q), (n - q, n), n - r, n),
        (r, n, (q, n), (0.0, n - q), 0.0, n - r), (0.0, r, (0.0, q), (q, 0.0), r, 0.0),
    ] {
        b.line_to(x, y);
        b.cubic_to(c.0, c.1, d.0, d.1, ex, ey);
    }
    b.close();
    let mut mask = tiny_skia::Mask::new(px, px)?;
    mask.fill_path(&b.finish()?, tiny_skia::FillRule::Winding, true, Transform::identity());
    pm.apply_mask(&mask);
    Some(pm)
}
